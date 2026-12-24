//! CLI side of an exec session.

use crate::config::runtime_dir;
use crate::proto::{self, frame, Ctl, ExecSpec};
use anyhow::{bail, Context, Result};
use nix::sys::termios::{self, SetArg, Termios};
use std::io::IsTerminal;
use std::process::Command;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::signal::unix::{signal, SignalKind};

struct RawMode(Termios);

impl RawMode {
    fn enable() -> Result<RawMode> {
        let old = termios::tcgetattr(std::io::stdin())?;
        let mut raw = old.clone();
        termios::cfmakeraw(&mut raw);
        termios::tcsetattr(std::io::stdin(), SetArg::TCSANOW, &raw)?;
        Ok(RawMode(old))
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(std::io::stdin(), SetArg::TCSANOW, &self.0);
    }
}

fn window() -> (u16, u16) {
    let mut w: libc::winsize = unsafe { std::mem::zeroed() };
    match unsafe { libc::ioctl(0, libc::TIOCGWINSZ as _, &mut w) } {
        0 if w.ws_row > 0 => (w.ws_row, w.ws_col),
        _ => (24, 80),
    }
}

/// When we run for someone over SSH and they disconnect, nobody tells us. But our
/// output then has no reader any more, so stop, which also stops the command.
pub fn exit_with_reader() {
    std::thread::spawn(|| loop {
        let mut p = libc::pollfd { fd: 1, events: 0, revents: 0 };
        let n = unsafe { libc::poll(&mut p, 1, -1) };
        if n > 0 && p.revents & (libc::POLLERR | libc::POLLHUP) != 0 {
            std::process::exit(129);
        }
        std::thread::sleep(Duration::from_millis(100));
    });
}

pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub fn exec(name: &str, spec: ExecSpec) -> Result<i32> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let r = rt.block_on(session(name, spec));
    rt.shutdown_background(); // a pending stdin read cannot be cancelled
    r
}

async fn session(name: &str, mut spec: ExecSpec) -> Result<i32> {
    (spec.rows, spec.cols) = window();
    let tty = spec.tty;
    let mut s = UnixStream::connect(runtime_dir(name)?.join("ctl.sock")).await.with_context(|| format!("sandbox {name} is not running"))?;
    proto::send(&mut s, &Ctl::Exec { spec }).await?;
    let (mut r, mut w) = s.into_split();
    let _raw = if tty { Some(RawMode::enable()?) } else { None };

    let input = async {
        let mut stdin = tokio::io::stdin();
        let mut winch = signal(SignalKind::window_change())?;
        let mut buf = vec![0; 32 << 10];
        let mut open = true;
        loop {
            tokio::select! {
                n = stdin.read(&mut buf), if open => {
                    let n = n.unwrap_or(0);
                    open = n > 0;
                    frame::write(&mut w, frame::STDIN, &buf[..n]).await?;
                }
                _ = winch.recv(), if tty => {
                    let (rows, cols) = window();
                    frame::write(&mut w, frame::RESIZE, &[rows.to_be_bytes(), cols.to_be_bytes()].concat()).await?;
                }
                else => std::future::pending().await,
            }
        }
        #[allow(unreachable_code)]
        anyhow::Ok(())
    };
    let output = async {
        let (mut out, mut err) = (tokio::io::stdout(), tokio::io::stderr());
        loop {
            let (kind, data) = frame::read(&mut r).await.context("the sandbox stopped or dropped the session")?;
            match kind {
                frame::STDOUT => {
                    out.write_all(&data).await?;
                    out.flush().await?;
                }
                frame::STDERR => {
                    err.write_all(&data).await?;
                    err.flush().await?;
                }
                frame::EXIT if data.len() == 4 => return Ok(i32::from_be_bytes(data.try_into().unwrap())),
                frame::ERROR => bail!("{}", String::from_utf8_lossy(&data)),
                _ => {}
            }
        }
    };
    let (mut int, mut term) = (signal(SignalKind::interrupt())?, signal(SignalKind::terminate())?);
    tokio::pin!(output);
    tokio::select! {
        r = &mut output => r,
        // Input can fail first when the command exits early; its result still matters.
        _ = input => output.await,
        _ = int.recv() => Ok(130),
        _ = term.recv() => Ok(143),
    }
}

/// Start the daemon and wait until the sandbox accepts sessions.
pub fn start(name: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let run = runtime_dir(name)?;
    if crate::daemon::is_running(&run) {
        return wait_ready(name, None);
    }
    let _ = std::fs::remove_file(run.join("ctl.sock"));
    let log = crate::config::sandbox_dir(name)?.join("daemon.log");
    let f = std::fs::File::create(&log)?;
    let mut c = Command::new(std::env::current_exe()?);
    c.args(["__daemon", name]).current_dir("/").stdin(std::process::Stdio::null()).stdout(f.try_clone()?).stderr(f);
    unsafe { c.pre_exec(|| nix::unistd::setsid().map(drop).map_err(Into::into)) };
    let child = c.spawn()?;
    wait_ready(name, Some((child, log)))
}

fn wait_ready(name: &str, mut child: Option<(std::process::Child, std::path::PathBuf)>) -> Result<()> {
    let run = runtime_dir(name)?;
    let t = Instant::now();
    while std::os::unix::net::UnixStream::connect(run.join("ctl.sock")).is_err() {
        if let Some((c, log)) = &mut child {
            if c.try_wait()?.is_some() {
                bail!("could not start sandbox {name}:\n{}", std::fs::read_to_string(log)?.trim());
            }
        } else if !crate::daemon::is_running(&run) {
            // It was on its way down, for example after being idle.
            return start(name);
        }
        if t.elapsed() > Duration::from_secs(180) {
            bail!("sandbox {name} did not become ready");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Ask the daemon something that it answers with one message.
pub fn ask<T: serde::de::DeserializeOwned>(name: &str, what: &Ctl) -> Result<T> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let mut s = UnixStream::connect(runtime_dir(name)?.join("ctl.sock")).await.with_context(|| format!("sandbox {name} is not running"))?;
        proto::send(&mut s, what).await?;
        let r = tokio::time::timeout(Duration::from_secs(20), proto::recv(&mut s)).await.context("no answer")?;
        r.with_context(|| format!("no answer from {name}: it was probably started by an older boxvm; stop and start it once"))
    })
}

pub fn stats(name: &str) -> Result<proto::Stats> {
    ask(name, &Ctl::Stats)
}

pub fn stop(name: &str) -> Result<()> {
    let run = runtime_dir(name)?;
    if !crate::daemon::is_running(&run) {
        return Ok(());
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        // Without its socket it is starting, or already stopping by itself.
        let t = Instant::now();
        while crate::daemon::is_running(&run) {
            if let Ok(mut s) = UnixStream::connect(run.join("ctl.sock")).await {
                return proto::send(&mut s, &Ctl::Stop).await;
            }
            anyhow::ensure!(t.elapsed() < Duration::from_secs(20), "sandbox {name} is still starting; try again");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    })?;
    let t = Instant::now();
    while crate::daemon::is_running(&run) {
        if t.elapsed() > Duration::from_secs(20) {
            bail!("sandbox {name} did not stop");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}
