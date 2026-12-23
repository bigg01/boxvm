//! Runs one command for an exec session and relays its input and output.

use crate::proto::{frame, ExecSpec};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use tokio_vsock::VsockStream;

struct User {
    uid: u32,
    gid: u32,
    groups: Vec<libc::gid_t>,
    home: String,
    shell: String,
}

/// `user[:group]`, each a name or a number.
fn lookup(spec: &str) -> Result<User> {
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let group = fs::read_to_string("/etc/group").unwrap_or_default();
    let (user, grp) = spec.split_once(':').map_or((spec, None), |(u, g)| (u, Some(g)));
    let row = passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f.len() >= 7 && (f[0] == user || f[2] == user));
    let (name, mut u) = match row {
        Some(f) => {
            let shell = if f[6].is_empty() { "/bin/sh" } else { f[6] };
            (f[0].to_string(), User { uid: f[2].parse()?, gid: f[3].parse()?, groups: vec![], home: f[5].into(), shell: shell.into() })
        }
        None => {
            let uid = user.parse().with_context(|| format!("no user {user:?} in the image"))?;
            (String::new(), User { uid, gid: 0, groups: vec![], home: "/".into(), shell: "/bin/sh".into() })
        }
    };
    let groups: Vec<Vec<&str>> = group.lines().map(|l| l.split(':').collect()).filter(|f: &Vec<_>| f.len() >= 4).collect();
    if let Some(g) = grp {
        u.gid = match groups.iter().find(|f| f[0] == g) {
            Some(f) => f[2].parse()?,
            None => g.parse().with_context(|| format!("no group {g:?} in the image"))?,
        };
    }
    u.groups = groups.iter().filter(|f| f[3].split(',').any(|m| m == name && !name.is_empty())).filter_map(|f| f[2].parse().ok()).collect();
    u.groups.push(u.gid);
    u.groups.sort();
    u.groups.dedup();
    Ok(u)
}

fn spawn(spec: &ExecSpec) -> Result<(Child, Option<OwnedFd>)> {
    let u = lookup(spec.user.as_deref().filter(|u| !u.is_empty()).unwrap_or("0"))?;
    let mut argv = spec.argv.clone();
    if argv.is_empty() {
        let sh = ["/bin/bash", &u.shell, "/bin/sh"].into_iter().find(|s| fs::metadata(s).is_ok()).context("no shell in the image")?;
        argv = vec![sh.to_string(), "-l".into()];
    }
    let mut env: BTreeMap<&str, &str> = BTreeMap::new();
    env.insert("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin");
    env.insert("HOME", &u.home);
    env.extend(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let cwd = spec.cwd.as_deref().filter(|c| !c.is_empty()).unwrap_or("/");
    if !fs::metadata(cwd).is_ok_and(|m| m.is_dir()) {
        bail!("working directory {cwd} does not exist in the sandbox");
    }
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..]).env_clear().envs(env).current_dir(cwd);
    let mut master = None;
    if spec.tty {
        let size = nix::pty::Winsize { ws_row: spec.rows, ws_col: spec.cols, ws_xpixel: 0, ws_ypixel: 0 };
        let pty = nix::pty::openpty(&size, None)?;
        nix::fcntl::fcntl(&pty.master, nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC))?;
        nix::unistd::fchown(std::os::fd::AsFd::as_fd(&pty.slave), Some(u.uid.into()), None)?;
        c.stdin(pty.slave.try_clone()?).stdout(pty.slave.try_clone()?).stderr(pty.slave);
        master = Some(pty.master);
    } else {
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    }
    let tty = spec.tty;
    unsafe {
        c.pre_exec(move || {
            let ok = |r: i32| if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) };
            ok(libc::setsid())?;
            if tty {
                ok(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
            }
            ok(libc::setgroups(u.groups.len() as _, u.groups.as_ptr()))?;
            ok(libc::setgid(u.gid))?;
            ok(libc::setuid(u.uid))
        });
    }
    let child = c.spawn().with_context(|| format!("cannot run {:?}", argv[0]))?;
    Ok((child, master))
}

async fn pump(mut r: impl AsyncRead + Unpin, kind: u8, tx: mpsc::Sender<(u8, Vec<u8>)>) {
    let mut buf = vec![0; 32 << 10];
    // A pty reports EIO once its last user is gone.
    while let Ok(n @ 1..) = r.read(&mut buf).await {
        if tx.send((kind, buf[..n].to_vec())).await.is_err() {
            return;
        }
    }
}

pub async fn serve(s: VsockStream, spec: ExecSpec) {
    let (mut r, mut w) = tokio::io::split(s);
    let (mut child, master) = match spawn(&spec) {
        Ok(x) => x,
        Err(e) => {
            let _ = frame::write(&mut w, frame::ERROR, format!("{e:#}").as_bytes()).await;
            return;
        }
    };
    let pid = child.id().unwrap_or(0) as i32;
    let (tx, mut rx) = mpsc::channel::<(u8, Vec<u8>)>(16);
    let mut pumps = tokio::task::JoinSet::new();
    let mut stdin: Option<Box<dyn AsyncWrite + Unpin + Send>>;
    let mut resize = None;
    if let Some(m) = master {
        let file = |fd: OwnedFd| tokio::fs::File::from_std(fd.into());
        let (Ok(a), Ok(b)) = (m.try_clone(), m.try_clone()) else { return };
        pumps.spawn(pump(file(a), frame::STDOUT, tx.clone()));
        stdin = Some(Box::new(file(b)));
        resize = Some(m);
    } else {
        pumps.spawn(pump(child.stdout.take().unwrap(), frame::STDOUT, tx.clone()));
        pumps.spawn(pump(child.stderr.take().unwrap(), frame::STDERR, tx.clone()));
        stdin = Some(Box::new(child.stdin.take().unwrap()));
    }
    let input = tokio::spawn(async move {
        while let Ok((kind, data)) = frame::read(&mut r).await {
            match kind {
                frame::STDIN if data.is_empty() => stdin = None,
                frame::STDIN => {
                    if let Some(f) = &mut stdin {
                        if f.write_all(&data).await.is_err() || f.flush().await.is_err() {
                            stdin = None;
                        }
                    }
                }
                frame::RESIZE if data.len() == 4 => {
                    if let Some(m) = &resize {
                        let n = |i: usize| u16::from_be_bytes([data[i], data[i + 1]]);
                        let size = libc::winsize { ws_row: n(0), ws_col: n(2), ws_xpixel: 0, ws_ypixel: 0 };
                        unsafe { libc::ioctl(m.as_raw_fd(), libc::TIOCSWINSZ as _, &size) };
                    }
                }
                _ => {}
            }
        }
        // The client went away.
        unsafe {
            libc::kill(-pid, libc::SIGHUP);
            tokio::time::sleep(Duration::from_millis(500)).await;
            libc::kill(-pid, libc::SIGKILL);
        }
    });
    let output = tokio::spawn(async move {
        while let Some((kind, data)) = rx.recv().await {
            if frame::write(&mut w, kind, &data).await.is_err() {
                break;
            }
        }
        w
    });
    let status = child.wait().await;
    // Deliver remaining output, but do not wait for daemons that inherited the pipes.
    loop {
        tokio::select! {
            r = pumps.join_next() => if r.is_none() { break },
            _ = tokio::time::sleep(Duration::from_millis(300)) => if tx.capacity() == tx.max_capacity() { break },
        }
    }
    input.abort();
    pumps.abort_all();
    drop(pumps);
    drop(tx);
    let Ok(Ok(mut w)) = tokio::time::timeout(Duration::from_secs(30), output).await else { return };
    let code = status.map_or(255, |s| s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)));
    let _ = frame::write(&mut w, frame::EXIT, &code.to_be_bytes()).await;
    let _ = w.shutdown().await;
}
