//! The guest side: PID 1 and the agent. Nothing here is trusted by the host.

mod exec;
mod net;

use crate::proto::{self, BootConfig, FromGuest, Hello, ToGuest};
use anyhow::{bail, Context, Result};
use nix::mount::{mount, MsFlags};
use nix::sys::wait::{waitpid, WaitPidFlag};
use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio_vsock::{VsockAddr, VsockStream, VMADDR_CID_HOST};

/// Entry point as PID 1 of the VM. Never returns.
pub fn init() -> ! {
    if let Err(e) = boot() {
        eprintln!("boxvm-init: {e:#}");
    }
    power_off()
}

fn power_off() -> ! {
    nix::unistd::sync();
    let _ = mount(None::<&str>, "/", None::<&str>, MsFlags::MS_REMOUNT | MsFlags::MS_RDONLY, None::<&str>);
    let _ = nix::sys::reboot::reboot(nix::sys::reboot::RebootMode::RB_POWER_OFF);
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

fn mnt(src: &str, dst: &str, kind: &str, flags: MsFlags, data: &str) -> Result<()> {
    fs::create_dir_all(dst).with_context(|| format!("creating {dst}"))?;
    mount(Some(src), dst, Some(kind), flags, Some(data)).with_context(|| format!("mounting {kind} on {dst}"))
}

fn load_module(image: &[u8]) -> Result<()> {
    let r = unsafe { libc::syscall(libc::SYS_init_module, image.as_ptr(), image.len(), c"".as_ptr()) };
    match nix::errno::Errno::result(r) {
        Ok(_) | Err(nix::errno::Errno::EEXIST) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn read_modules(list: &str) -> Result<Vec<(String, Vec<u8>)>> {
    fs::read_to_string(format!("/modules/{list}.list"))?
        .lines().map(|l| Ok((l.to_string(), fs::read(format!("/modules/{l}"))?))).collect()
}

fn boot() -> Result<()> {
    let sec = MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC;
    mnt("dev", "/dev", "devtmpfs", MsFlags::MS_NOSUID, "mode=0755")?;
    mnt("proc", "/proc", "proc", sec, "")?;
    let cmdline = fs::read_to_string("/proc/cmdline")?;
    let port: u32 = cmdline.split_whitespace().find_map(|a| a.strip_prefix("boxvm.port=")).context("no port")?.parse()?;
    for (name, image) in read_modules("boot")? {
        // Some are CPU-specific and may legitimately refuse to load.
        if let Err(e) = load_module(&image) {
            eprintln!("boxvm-init: module {name}: {e}");
        }
    }
    let late = read_modules("late")?;
    for _ in 0..200 {
        if Path::new("/dev/vda").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    mnt("/dev/vda", "/root", "ext4", MsFlags::MS_NOATIME, "discard")?;
    grow_root()?;

    // switch_root; dropping the initramfs files gives their memory back.
    for f in fs::read_dir("/modules")?.flatten() {
        let _ = fs::remove_file(f.path());
    }
    let _ = fs::remove_file("/init");
    fs::create_dir_all("/root/dev")?;
    mount(Some("/dev"), "/root/dev", None::<&str>, MsFlags::MS_MOVE, None::<&str>)?;
    nix::mount::umount("/proc")?;
    std::env::set_current_dir("/root")?;
    mount(Some("."), "/", None::<&str>, MsFlags::MS_MOVE, None::<&str>)?;
    nix::unistd::chroot(".")?;
    std::env::set_current_dir("/")?;

    mnt("proc", "/proc", "proc", sec, "")?;
    mnt("sys", "/sys", "sysfs", sec, "")?;
    mnt("cgroup2", "/sys/fs/cgroup", "cgroup2", sec, "")?;
    mnt("devpts", "/dev/pts", "devpts", MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC, "gid=5,mode=620,ptmxmode=666")?;
    mnt("shm", "/dev/shm", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV, "mode=1777")?;
    mnt("run", "/run", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV, "mode=0755")?;
    for (l, t) in [("/dev/fd", "/proc/self/fd"), ("/dev/stdin", "/proc/self/fd/0"), ("/dev/stdout", "/proc/self/fd/1"), ("/dev/stderr", "/proc/self/fd/2")] {
        let _ = std::os::unix::fs::symlink(t, l);
    }
    let _ = fs::set_permissions("/dev/ptmx", std::os::unix::fs::PermissionsExt::from_mode(0o666));

    // PID 1 only reaps; the agent is a child so that its own waits do not race.
    match unsafe { nix::unistd::fork()? } {
        nix::unistd::ForkResult::Child => {
            let r = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(anyhow::Error::from).and_then(|rt| rt.block_on(agent(port, late)));
            if let Err(e) = &r {
                eprintln!("boxvm-agent: {e:#}");
            }
            std::process::exit(r.is_err() as i32)
        }
        nix::unistd::ForkResult::Parent { child } => loop {
            match waitpid(None, None::<WaitPidFlag>) {
                Ok(st) if st.pid() == Some(child) => return Ok(()),
                Err(nix::errno::Errno::ECHILD) => return Ok(()),
                _ => {}
            }
        },
    }
}

/// The image's filesystem is small; expand it to the sandbox's disk size.
fn grow_root() -> Result<()> {
    nix::ioctl_write_ptr!(ext4_resize, b'f', 16, u64);
    fs::create_dir_all("/sys")?;
    mnt("sys", "/sys", "sysfs", MsFlags::empty(), "")?;
    let sectors: u64 = fs::read_to_string("/sys/block/vda/size")?.trim().parse()?;
    nix::mount::umount("/sys")?;
    let st = nix::sys::statvfs::statvfs("/root")?;
    let blocks = sectors * 512 / st.fragment_size() as u64;
    let dir = fs::File::open("/root")?;
    unsafe { ext4_resize(std::os::fd::AsRawFd::as_raw_fd(&dir), &blocks) }.context("growing the root filesystem")?;
    Ok(())
}

async fn dial(port: u32, hello: &Hello) -> Result<VsockStream> {
    let mut s = VsockStream::connect(VsockAddr::new(VMADDR_CID_HOST, port)).await?;
    proto::send(&mut s, hello).await?;
    Ok(s)
}

async fn agent(port: u32, late: Vec<(String, Vec<u8>)>) -> Result<()> {
    let mut control = dial(port, &Hello::Control).await.context("connecting to the host")?;
    let ToGuest::Boot(cfg) = proto::recv(&mut control).await? else { bail!("expected boot config") };
    if let Err(e) = setup(&cfg, port).await {
        proto::send(&mut control, &FromGuest::Failed { error: format!("{e:#}") }).await?;
        return Err(e);
    }
    proto::send(&mut control, &FromGuest::Ready).await?;
    std::thread::spawn(move || {
        for (name, image) in late {
            if let Err(e) = load_module(&image) {
                eprintln!("boxvm-agent: module {name}: {e}");
            }
        }
    });

    // When the host goes away, so does the VM.
    while let Ok(msg) = proto::recv(&mut control).await {
        match msg {
            ToGuest::Exec { id, spec } => {
                tokio::spawn(async move {
                    if let Ok(s) = dial(port, &Hello::Session { id }).await {
                        exec::serve(s, spec).await;
                    }
                });
            }
            ToGuest::Dial { id, port: p } => {
                tokio::spawn(async move {
                    // Connect locally first: on failure the caller sees a closed connection.
                    let local = tokio::net::TcpStream::connect(("127.0.0.1", p)).await;
                    if let (Ok(mut s), Ok(mut l)) = (dial(port, &Hello::Session { id }).await, local) {
                        let _ = tokio::io::copy_bidirectional(&mut s, &mut l).await;
                    }
                });
            }
            ToGuest::Time { unix_ms } => set_clock(unix_ms),
            ToGuest::Shutdown => break,
            ToGuest::Boot(_) => {}
        }
    }
    let all = nix::unistd::Pid::from_raw(-1);
    let _ = nix::sys::signal::kill(all, nix::sys::signal::Signal::SIGTERM);
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if user_processes() == 0 {
            break;
        }
    }
    let _ = nix::sys::signal::kill(all, nix::sys::signal::Signal::SIGKILL);
    Ok(())
}

/// Processes other than init, the agent and kernel threads.
fn user_processes() -> usize {
    let me = std::process::id();
    let Ok(d) = fs::read_dir("/proc") else { return 0 };
    d.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&p| p > 2 && p != me)
        .filter(|p| fs::read(format!("/proc/{p}/cmdline")).is_ok_and(|c| !c.is_empty()))
        .count()
}

fn set_clock(unix_ms: i64) {
    use nix::time::{clock_gettime, clock_settime, ClockId};
    let Ok(now) = clock_gettime(ClockId::CLOCK_REALTIME) else { return };
    let now_ms = now.tv_sec() * 1000 + now.tv_nsec() / 1_000_000;
    if (now_ms - unix_ms).abs() > 1000 {
        let t = nix::sys::time::TimeSpec::new(unix_ms / 1000, unix_ms % 1000 * 1_000_000);
        let _ = clock_settime(ClockId::CLOCK_REALTIME, t);
    }
}

async fn setup(cfg: &BootConfig, port: u32) -> Result<()> {
    nix::unistd::sethostname(&cfg.hostname)?;
    for m in &cfg.mounts {
        let flags = MsFlags::MS_NOSUID | MsFlags::MS_NODEV | if m.read_only { MsFlags::MS_RDONLY } else { MsFlags::empty() };
        mnt(&m.tag, &m.target, "virtiofs", flags, "")?;
    }
    let etc = |name: &str, text: String| -> Result<()> {
        let p = Path::new("/etc").join(name);
        fs::create_dir_all("/etc")?;
        if p.is_symlink() {
            fs::remove_file(&p)?;
        }
        fs::write(&p, text).with_context(|| format!("writing {}", p.display()))
    };
    etc("hostname", format!("{}\n", cfg.hostname))?;
    etc("hosts", format!("127.0.0.1 localhost {}\n::1 localhost ip6-localhost\n", cfg.hostname))?;
    etc("resolv.conf", format!("nameserver {}\n", net::GATEWAY))?;
    net::configure().context("configuring the network")?;
    net::serve(port).await.context("starting the network relay")
}
