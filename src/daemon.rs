//! One daemon per running sandbox. It owns the VM and virtiofsd processes, is
//! the guest's only way to reach the network, and relays exec sessions.

use crate::config::{private_dir, runtime_dir, sandbox_dir, Port, Sandbox};
use crate::policy::{self, Sni};
use crate::proto::{self, frame, BootConfig, Ctl, ExecSpec, FromGuest, GuestMount, Hello, Job, JobState, Sample, Stats, ToGuest, SAMPLE_SECS};
use crate::watch::{record, Alert, Watch};
use crate::{gateway, setup, vmm};
use anyhow::{bail, Context, Result};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{self, Poll};
use std::time::{Duration, Instant};
use tokio::io::{copy_bidirectional, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream, UnixListener, UnixStream};
use tokio::sync::{mpsc, oneshot, watch, Semaphore};
use tokio::time::timeout;
use tokio_vsock::{VsockAddr, VsockListener, VsockStream, VMADDR_CID_HOST};

const VMADDR_PORT_ANY: u32 = u32::MAX;

/// A log the guest can fill but not grow without bound: it keeps one old generation.
pub struct CappedLog {
    path: PathBuf,
    file: fs::File,
    size: u64,
    max: u64,
}

impl CappedLog {
    pub fn open(path: PathBuf, max: u64) -> Result<CappedLog> {
        let file = fs::OpenOptions::new().create(true).append(true).mode(0o600).open(&path)?;
        let size = file.metadata()?.len();
        Ok(CappedLog { path, file, size, max })
    }
    pub fn write(&mut self, b: &[u8]) {
        if self.size + b.len() as u64 > self.max {
            let mut old = self.path.clone().into_os_string();
            old.push(".old");
            let _ = fs::rename(&self.path, old);
            match fs::OpenOptions::new().create(true).append(true).mode(0o600).open(&self.path) {
                Ok(f) => (self.file, self.size) = (f, 0),
                Err(_) => return,
            }
        }
        self.size += b.len() as u64;
        let _ = self.file.write_all(b);
    }
}

struct Daemon {
    name: String,
    control: mpsc::Sender<ToGuest>,
    waiting: Mutex<HashMap<u64, oneshot::Sender<VsockStream>>>,
    next_id: AtomicU64,
    net_log: Mutex<CappedLog>,
    mcp_log: Mutex<CappedLog>,
    /// Caps what a guest can make the host hold open.
    slots: Arc<Semaphore>,
    stop: mpsc::Sender<()>,
    /// When something last happened. Does not advance while the host is suspended.
    active: Mutex<Instant>,
    /// Commands that someone waits for, which may be silent for long.
    commands: AtomicUsize,
    /// Set to the reason just before it stops by itself.
    farewell: watch::Sender<Option<String>>,
    started: Instant,
    cpus: u32,
    memory_mib: u64,
    vm: u32,
    received: AtomicU64,
    sent: AtomicU64,
    history: Mutex<VecDeque<Sample>>,
    /// Running jobs. Sending asks one to stop, and is answered when it has.
    jobs: Mutex<HashMap<u64, mpsc::Sender<oneshot::Sender<()>>>>,
    alarms: Mutex<Watch>,
    /// The guest is shutting down, which ends its jobs.
    stopping: AtomicBool,
}

/// Counts data in either direction as activity.
struct Watched<'a, S>(S, &'a Daemon);

impl<S: AsyncRead + Unpin> AsyncRead for Watched<'_, S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut task::Context, buf: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        let r = Pin::new(&mut self.0).poll_read(cx, buf);
        if r.is_ready() {
            self.1.touch();
        }
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<'_, S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut task::Context, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        self.1.touch();
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut task::Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut task::Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// CPU time of a process and its descendants. Measured here and not in the
/// guest, which could claim anything.
fn usage(pid: u32) -> (Duration, u64) {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    // The name, in parentheses, may contain spaces.
    let fields: Vec<u64> = stat.rsplit(')').next().unwrap_or("").split_whitespace().map(|n| n.parse().unwrap_or(0)).collect();
    let field = |n: usize| fields.get(n).copied().unwrap_or(0);
    let conf = |v, or| nix::unistd::sysconf(v).ok().flatten().unwrap_or(or) as u64;
    let mut cpu = Duration::from_millis((field(11) + field(12)) * 1000 / conf(nix::unistd::SysconfVar::CLK_TCK, 100));
    let mut memory = field(21) * conf(nix::unistd::SysconfVar::PAGE_SIZE, 4096);
    let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default();
    for (c, m) in children.split_whitespace().filter_map(|c| c.parse().ok()).map(usage) {
        cpu += c;
        memory += m;
    }
    (cpu, memory)
}

fn cpu_time(pid: u32) -> Duration {
    usage(pid).0
}

/// Keeps the last ten minutes, so that a graph is there as soon as someone looks.
async fn sample(d: Arc<Daemon>, vm: u32, cpus: u32) {
    let traffic = || d.received.load(Ordering::Relaxed) + d.sent.load(Ordering::Relaxed);
    let (mut cpu, mut net, mut at) = (cpu_time(vm), traffic(), Instant::now());
    loop {
        tokio::time::sleep(Duration::from_secs(SAMPLE_SECS)).await;
        let ((now, memory_bytes), total, secs) = (usage(vm), traffic(), at.elapsed().as_secs_f64());
        let cpu_percent = (now.saturating_sub(cpu).as_secs_f64() / secs / f64::from(cpus) * 1000.0).round().min(1000.0) / 10.0;
        let s = Sample { cpu_percent, memory_bytes, network_bytes_per_second: ((total - net) as f64 / secs) as u64 };
        (cpu, net, at) = (now, total, Instant::now());
        let alerts = d.alarms.lock().unwrap().usage(at, cpu_percent, d.sent.load(Ordering::Relaxed));
        alerts.into_iter().for_each(|a| d.alert(Some(a)));
        let mut h = d.history.lock().unwrap();
        if h.len() >= 600 / SAMPLE_SECS as usize {
            h.pop_front();
        }
        h.push_back(s);
    }
}

/// Counts what goes through a connection to the outside.
struct Counted<'a, S>(S, &'a Daemon);

impl<S: AsyncRead + Unpin> AsyncRead for Counted<'_, S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut task::Context, buf: &mut ReadBuf) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let r = Pin::new(&mut self.0).poll_read(cx, buf);
        self.1.received.fetch_add((buf.filled().len() - before) as u64, Ordering::Relaxed);
        r
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<'_, S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut task::Context, b: &[u8]) -> Poll<std::io::Result<usize>> {
        let r = Pin::new(&mut self.0).poll_write(cx, b);
        if let Poll::Ready(Ok(n)) = r {
            self.1.sent.fetch_add(n as u64, Ordering::Relaxed);
        }
        r
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut task::Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut task::Context) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// An idle guest needs about 1% of a core; more than this is work.
const BUSY: f64 = 0.05;

/// Stop the sandbox once nothing has happened for the configured time. That is
/// read again every time, so that a change applies at once.
async fn stop_when_idle(d: Arc<Daemon>, vm: u32) {
    let (mut cpu, mut at) = (cpu_time(vm), Instant::now());
    loop {
        let limit = Sandbox::load(&d.name).map_or(crate::config::DEFAULT_IDLE_SECS, |s| s.idle());
        tokio::time::sleep(Duration::from_secs(if limit == 0 { 15 } else { (limit / 4).clamp(1, 15) })).await;
        let now = cpu_time(vm);
        if now.saturating_sub(cpu).as_secs_f64() > BUSY * at.elapsed().as_secs_f64() || d.commands.load(Ordering::Relaxed) > 0 {
            d.touch();
        }
        (cpu, at) = (now, Instant::now());
        // Not the value from before the sleep: it may have been changed since.
        let limit = Sandbox::load(&d.name).map_or(limit, |s| s.idle());
        if limit > 0 && d.active.lock().unwrap().elapsed().as_secs() >= limit {
            let why = format!("{} was stopped after {} without activity; its disk is kept. To change the time: boxvm idle {} TIME", d.name, crate::config::show_idle(limit), d.name);
            eprintln!("{why}");
            let _ = d.farewell.send(Some(why));
            let _ = d.stop.send(()).await;
            return;
        }
    }
}

pub fn main(name: &str) -> Result<()> {
    // Single-threaded: children use PR_SET_PDEATHSIG, which follows the spawning thread.
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(serve(name))
}

async fn serve(name: &str) -> Result<()> {
    let sb = Sandbox::load(name)?;
    sb.network.compile()?;
    let dir = sandbox_dir(name)?;
    let run = runtime_dir(name)?;
    let mut tries = 0;
    let _lock = loop {
        let f = fs::OpenOptions::new().create(true).write(true).truncate(false).open(run.join("lock"))?;
        match nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockExclusiveNonblock) {
            Ok(l) => break l,
            // `is_running` probes hold the lock for an instant.
            Err(_) if tries < 20 => tries += 1,
            Err(_) => bail!("sandbox {name} is already running"),
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let ctl_path = run.join("ctl.sock");
    let _ = fs::remove_file(&ctl_path);
    let sockets = run.join("vm");
    let _ = fs::remove_dir_all(&sockets);
    private_dir(sockets.clone())?;

    // Bind published ports first: a conflict should fail before the VM boots.
    let mut published = vec![];
    for p in &sb.ports {
        let l = TcpListener::bind((p.bind, p.host)).await.with_context(|| format!("publishing port {}:{}", p.bind, p.host))?;
        published.push((l, p.clone()));
    }

    let boot = setup::boot_files(false)?;
    let base = fs::canonicalize(fs::read_to_string(dir.join("base"))?).context("the sandbox's image disk is gone")?;
    let empty = run.join("empty");
    fs::write(&empty, "")?;

    let spawn = |cmd: std::process::Command, what: &str, stdout: Stdio| {
        tokio::process::Command::from(cmd).stdin(Stdio::null()).stdout(stdout).stderr(Stdio::inherit()).kill_on_drop(true).spawn()
            .with_context(|| format!("starting {what} through bubblewrap (is bwrap installed?)"))
    };
    let mut helpers = vec![];
    for (i, m) in sb.mounts.iter().enumerate() {
        let sock = format!("fs{i}.sock");
        let mut child = spawn(vmm::virtiofsd(m, &sock, &sockets, &empty, sb.share_uid())?, "virtiofsd", Stdio::null())?;
        let path = sockets.join(&sock);
        for n in 0.. {
            if path.exists() {
                break;
            }
            if let Some(st) = child.try_wait()? {
                bail!("virtiofsd for {} exited: {st}", m.source.display());
            }
            if n > 1000 {
                bail!("virtiofsd for {} did not start", m.source.display());
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        helpers.push(child);
    }

    for dev in ["/dev/kvm", "/dev/vhost-vsock"] {
        // Opening vhost-vsock also loads its module, without which the host has no CID.
        fs::OpenOptions::new().read(true).write(true).open(dev)
            .with_context(|| format!("opening {dev}; you may need to join the 'kvm' group"))?;
    }
    let listener = VsockListener::bind(VsockAddr::new(VMADDR_CID_HOST, VMADDR_PORT_ANY)).context("listening on vsock")?;
    let port = listener.local_addr()?.port();
    let cid = pick_cid()?;
    vmm::grow_disk(&base, &dir.join("disk.qcow2"), sb.disk_mib)?;
    let files = vmm::VmFiles { boot: &boot, base: &base, disk: &dir.join("disk.qcow2"), sockets: &sockets, cid, port };
    let mut vm = spawn(vmm::qemu(&sb, &files)?, "QEMU", Stdio::piped())?;
    let mut console = vm.stdout.take().unwrap();
    let mut console_log = CappedLog::open(dir.join("console.log"), 1 << 20)?;
    tokio::spawn(async move {
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = console.read(&mut buf).await {
            console_log.write(&buf[..n]);
        }
    });

    // The first connection from our CID is the agent's control channel. It is
    // made before any guest program runs, so nothing else can claim it.
    let deadline = tokio::time::sleep(Duration::from_secs(20));
    tokio::pin!(deadline);
    let mut control = loop {
        tokio::select! {
            r = listener.accept() => {
                let (mut s, peer) = r?;
                if peer.cid() == cid && matches!(proto::recv(&mut s).await?, Hello::Control) {
                    break s;
                }
            }
            st = vm.wait() => bail!("the VM exited during boot ({}); console:\n{}", st?, console_tail(&dir)),
            _ = &mut deadline => bail!("the VM did not boot in time; console:\n{}", console_tail(&dir)),
        }
    };
    let mounts = sb.mounts.iter().enumerate()
        .map(|(i, m)| GuestMount { tag: format!("fs{i}"), target: m.target.clone(), read_only: m.read_only }).collect();
    proto::send(&mut control, &ToGuest::Boot(BootConfig { hostname: name.into(), mounts })).await?;
    match timeout(Duration::from_secs(60), proto::recv(&mut control)).await.context("the guest agent did not become ready")?? {
        FromGuest::Ready => {}
        FromGuest::Failed { error } => bail!("guest setup failed: {error}"),
    }

    let (control_tx, mut control_rx) = mpsc::channel::<ToGuest>(64);
    let (stop_tx, mut stop_rx) = mpsc::channel(1);
    let vm_pid = vm.id().context("the VM exited")?;
    let d = Arc::new(Daemon {
        name: name.into(),
        control: control_tx,
        waiting: Default::default(),
        next_id: AtomicU64::new(1),
        net_log: Mutex::new(CappedLog::open(dir.join("net.log"), 8 << 20)?),
        mcp_log: Mutex::new(CappedLog::open(dir.join("mcp.log"), 8 << 20)?),
        slots: Arc::new(Semaphore::new(2048)),
        stop: stop_tx,
        active: Mutex::new(Instant::now()),
        commands: AtomicUsize::new(0),
        farewell: watch::channel(None).0,
        started: Instant::now(),
        cpus: sb.cpus,
        memory_mib: sb.memory_mib,
        vm: vm_pid,
        received: AtomicU64::new(0),
        sent: AtomicU64::new(0),
        history: Default::default(),
        jobs: Default::default(),
        alarms: Default::default(),
        stopping: AtomicBool::new(false),
    });
    end_old_jobs(name)?;
    tokio::spawn(stop_when_idle(d.clone(), vm_pid));
    tokio::spawn(sample(d.clone(), vm_pid, sb.cpus));
    tokio::spawn(async move {
        // The guest clock stops while the host is suspended, so keep correcting it.
        let mut tick = tokio::time::interval(Duration::from_secs(20));
        loop {
            let msg = tokio::select! {
                m = control_rx.recv() => match m { Some(m) => m, None => return },
                _ = tick.tick() => ToGuest::Time {
                    unix_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64),
                },
            };
            if proto::send(&mut control, &msg).await.is_err() {
                return;
            }
        }
    });
    for (l, p) in published {
        tokio::spawn(publish(d.clone(), l, p));
    }
    // Its existence tells the CLI that the sandbox is ready.
    let ctl = UnixListener::bind(&ctl_path)?;

    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let stopping = loop {
        tokio::select! {
            r = listener.accept() => match r {
                Ok((s, peer)) if peer.cid() == cid => {
                    if let Ok(slot) = d.slots.clone().try_acquire_owned() {
                        let d = d.clone();
                        tokio::spawn(async move {
                            let _slot = slot;
                            if let Err(e) = from_guest(d, s).await {
                                eprintln!("guest connection: {e:#}");
                            }
                        });
                    }
                }
                Ok(_) => {}
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
            r = ctl.accept() => {
                if let Ok((s, _)) = r {
                    let d = d.clone();
                    tokio::spawn(async move {
                        if let Err(e) = from_cli(d, s).await {
                            eprintln!("session: {e:#}");
                        }
                    });
                }
            }
            _ = stop_rx.recv() => break true,
            _ = term.recv() => break true,
            st = vm.wait() => {
                let st = st?;
                anyhow::ensure!(st.success(), "QEMU failed: {st}");
                break false;
            }
        }
    };
    let _ = fs::remove_file(&ctl_path);
    if stopping {
        d.stopping.store(true, Ordering::Relaxed);
        let _ = d.control.send(ToGuest::Shutdown).await;
        if timeout(Duration::from_secs(10), vm.wait()).await.is_err() {
            eprintln!("guest did not shut down in time; killing it");
            let _ = vm.kill().await;
        }
    }
    for mut h in helpers {
        let _ = h.kill().await;
    }
    Ok(())
}

fn console_tail(dir: &Path) -> String {
    let b = fs::read(dir.join("console.log")).unwrap_or_default();
    let text = String::from_utf8_lossy(&b[b.len().saturating_sub(2000)..]).into_owned();
    text.chars().filter(|c| *c == '\n' || !c.is_control()).collect()
}

/// CIDs are global to the machine. A random 30-bit one is effectively unique,
/// and QEMU refuses to start if it is taken.
fn pick_cid() -> Result<u32> {
    let mut b = [0; 4];
    std::io::Read::read_exact(&mut fs::File::open("/dev/urandom")?, &mut b)?;
    Ok((u32::from_ne_bytes(b) >> 2) + 1000)
}

impl Daemon {
    fn touch(&self) {
        *self.active.lock().unwrap() = Instant::now();
    }

    fn stats(&self) -> Stats {
        use std::os::unix::fs::MetadataExt;
        let history: Vec<Sample> = self.history.lock().unwrap().iter().cloned().collect();
        Stats {
            uptime_seconds: self.started.elapsed().as_secs(),
            cpu_percent: history.last().map_or(0.0, |s| s.cpu_percent),
            cpus: self.cpus,
            memory_limit_bytes: self.memory_mib << 20,
            memory_bytes: usage(self.vm).1,
            // Blocks, because the file is sparse.
            disk_bytes: sandbox_dir(&self.name).and_then(|p| Ok(fs::metadata(p.join("disk.qcow2"))?)).map_or(0, |m| m.blocks() * 512),
            received_bytes: self.received.load(Ordering::Relaxed),
            sent_bytes: self.sent.load(Ordering::Relaxed),
            history,
        }
    }

    /// Ask the guest to open a stream back to us.
    async fn open(&self, make: impl FnOnce(u64) -> ToGuest) -> Result<VsockStream> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, tx);
        self.control.send(make(id)).await.context("the guest agent is gone")?;
        let r = timeout(Duration::from_secs(15), rx).await;
        self.waiting.lock().unwrap().remove(&id);
        Ok(r.context("the guest agent did not answer")??)
    }

    fn log(&self, host: &str, port: u16, ip: Option<IpAddr>, verdict: Result<(), &str>) {
        let line = serde_json::json!({
            "time": humantime(), "verdict": if verdict.is_ok() { "allow" } else { "deny" },
            "host": host, "port": port, "ip": ip, "reason": verdict.err(),
        });
        self.net_log.lock().unwrap().write(format!("{line}\n").as_bytes());
        if verdict.is_err() {
            let private = host == policy::HOST_ALIAS || ip.is_some_and(|i| !policy::is_public(i));
            let a = self.alarms.lock().unwrap().refused(Instant::now(), host, private);
            self.alert(a);
        }
    }

    fn log_mcp(&self, plugin: &str, tool: &str, allowed: bool, reason: Option<&str>) {
        let line = serde_json::json!({
            "time": humantime(), "verdict": if allowed { "allow" } else { "deny" },
            "plugin": plugin, "tool": tool, "reason": reason,
        });
        self.mcp_log.lock().unwrap().write(format!("{line}\n").as_bytes());
        if !allowed {
            let a = self.alarms.lock().unwrap().refused_tool(Instant::now(), plugin, tool);
            self.alert(a);
        }
    }

    fn alert(&self, a: Option<Alert>) {
        let Some(a) = a else { return };
        match record(&self.name, a) {
            Ok(Some(why)) => {
                eprintln!("{why}");
                let _ = self.farewell.send(Some(why));
                let _ = self.stop.try_send(());
            }
            Ok(None) => {}
            Err(e) => eprintln!("warning: {e:#}"),
        }
    }
}

pub fn humantime() -> String {
    time_text(nix::time::clock_gettime(nix::time::ClockId::CLOCK_REALTIME).map_or(0, |t| t.tv_sec()))
}

pub fn time_text(t: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::gmtime_r(&t, &mut tm) };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

async fn publish(d: Arc<Daemon>, l: TcpListener, p: Port) {
    loop {
        let Ok((c, _)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let d = d.clone();
        tokio::spawn(async move {
            d.touch();
            if let Ok(g) = d.open(|id| ToGuest::Dial { id, port: p.guest }).await {
                let _ = copy_bidirectional(&mut Counted(c, &d), &mut Watched(g, &d)).await;
            }
        });
    }
}

async fn from_cli(d: Arc<Daemon>, mut s: UnixStream) -> Result<()> {
    match proto::recv(&mut s).await {
        Ok(Ctl::Exec { spec }) => {
            d.touch();
            // A terminal can be left open and forgotten, so only its data counts.
            let command = usize::from(!spec.tty);
            d.commands.fetch_add(command, Ordering::Relaxed);
            let r = d.open(|id| ToGuest::Exec { id, spec }).await;
            if let Ok(g) = r {
                session(&d, s, g).await;
                d.commands.fetch_sub(command, Ordering::Relaxed);
            } else {
                d.commands.fetch_sub(command, Ordering::Relaxed);
                r?;
            }
            d.touch();
        }
        Ok(Ctl::Stop) => {
            let _ = d.stop.try_send(());
        }
        Ok(Ctl::Stats) => {
            let stats = d.stats();
            proto::send(&mut s, &stats).await?;
        }
        Ok(Ctl::Job { spec }) => {
            let j = start_job(d, spec).await?;
            proto::send(&mut s, &j).await?;
        }
        Ok(Ctl::StopJob { id }) => {
            let job = d.jobs.lock().unwrap().get(&id).cloned();
            if let Some(j) = job {
                let (tx, rx) = oneshot::channel();
                let _ = j.send(tx).await;
                let _ = rx.await;
            }
            proto::send(&mut s, &()).await?;
        }
        Err(_) => {} // readiness probe
    }
    Ok(())
}

const JOBS_KEPT: usize = 50;

fn jobs_dir(name: &str) -> Result<PathBuf> {
    private_dir(sandbox_dir(name)?.join("jobs"))
}

fn save_job(dir: &Path, j: &Job) -> Result<()> {
    let tmp = dir.join(format!(".{}.tmp", j.id));
    fs::write(&tmp, serde_json::to_vec(j)?)?;
    Ok(fs::rename(&tmp, dir.join(format!("{}.json", j.id)))?)
}

/// What still counts as running ended with the VM before this one.
fn end_old_jobs(name: &str) -> Result<()> {
    let dir = jobs_dir(name)?;
    for mut j in crate::manage::load_jobs(name)?.into_iter().filter(|j| j.state == JobState::Running) {
        j.state = JobState::Stopped;
        save_job(&dir, &j)?;
    }
    Ok(())
}

async fn start_job(d: Arc<Daemon>, spec: ExecSpec) -> Result<Job> {
    let dir = jobs_dir(&d.name)?;
    // Before the first await, so that two of them cannot get the same number.
    let all = crate::manage::load_jobs(&d.name)?;
    let id = all.last().map_or(1, |j| j.id + 1);
    let mut j = Job { id, command: spec.argv.clone(), state: JobState::Running, code: None, started: humantime(), ended: None, error: None };
    save_job(&dir, &j)?;
    let done: Vec<_> = all.iter().filter(|j| j.state != JobState::Running).collect();
    for old in &done[..done.len().saturating_sub(JOBS_KEPT)] {
        for kind in ["json", "log", "log.old"] {
            let _ = fs::remove_file(dir.join(format!("{}.{kind}", old.id)));
        }
    }
    let mut log = CappedLog::open(dir.join(format!("{id}.log")), 8 << 20)?;
    let (tx, mut rx) = mpsc::channel::<oneshot::Sender<()>>(1);
    d.jobs.lock().unwrap().insert(id, tx);
    d.commands.fetch_add(1, Ordering::Relaxed);
    let first = j.clone();
    tokio::spawn(async move {
        let mut asked = None;
        let run = async {
            let guest = tokio::select! {
                g = d.open(|id| ToGuest::Exec { id, spec }) => g?,
                a = rx.recv() => {
                    asked = a;
                    return Ok(None);
                }
            };
            let (mut r, mut w) = tokio::io::split(Watched(guest, &d));
            frame::write(&mut w, frame::STDIN, &[]).await?;
            loop {
                let f = tokio::select! {
                    f = frame::read(&mut r) => f?,
                    a = rx.recv() => {
                        asked = a;
                        // Makes the agent end the command, and hang up when that is done.
                        let _ = w.shutdown().await;
                        let _ = timeout(Duration::from_secs(5), tokio::io::copy(&mut r, &mut tokio::io::sink())).await;
                        return Ok(None);
                    }
                };
                match f {
                    (frame::STDOUT | frame::STDERR, data) => log.write(&data),
                    (frame::EXIT, data) => return Ok(Some(i32::from_be_bytes(data[..].try_into()?))),
                    (frame::ERROR, data) => bail!("{}", String::from_utf8_lossy(&data[..data.len().min(1000)]).escape_debug()),
                    _ => {}
                }
            }
        };
        match run.await {
            _ if d.stopping.load(Ordering::Relaxed) => j.state = JobState::Stopped,
            Ok(None) => j.state = JobState::Stopped,
            Ok(c) => (j.state, j.code) = (JobState::Exited, c),
            Err(e) => (j.state, j.error) = (JobState::Failed, Some(format!("{e:#}"))),
        }
        j.ended = Some(humantime());
        if let Err(e) = save_job(&dir, &j) {
            eprintln!("job {id}: {e:#}");
        }
        d.jobs.lock().unwrap().remove(&id);
        d.commands.fetch_sub(1, Ordering::Relaxed);
        d.touch();
        if let Some(a) = asked {
            let _ = a.send(());
        }
    });
    Ok(first)
}

/// Relay an exec session until the guest is done. A quick command can end before
/// its input is forwarded; that write fails, but its output must still arrive.
async fn session(d: &Daemon, cli: UnixStream, guest: VsockStream) {
    let mut farewell = d.farewell.subscribe();
    let (mut cr, mut cw) = cli.into_split();
    let (mut gr, mut gw) = tokio::io::split(Watched(guest, d));
    let input = async {
        let _ = tokio::io::copy(&mut cr, &mut gw).await;
        let _ = gw.shutdown().await; // tells the guest that the client went away
        std::future::pending::<()>().await
    };
    let reason = tokio::select! {
        _ = tokio::io::copy(&mut gr, &mut cw) => None,
        _ = input => None,
        r = farewell.wait_for(|r| r.is_some()) => r.ok().and_then(|r| r.clone()),
    };
    if let Some(r) = reason {
        let _ = proto::frame::write(&mut cw, proto::frame::ERROR, r.as_bytes()).await;
    }
}

async fn from_guest(d: Arc<Daemon>, mut s: VsockStream) -> Result<()> {
    match timeout(Duration::from_secs(10), proto::recv(&mut s)).await?? {
        Hello::Control => bail!("unexpected control connection"),
        Hello::Session { id } => {
            if let Some(tx) = d.waiting.lock().unwrap().remove(&id) {
                let _ = tx.send(s);
            }
            Ok(())
        }
        Hello::Tcp { host, port } => {
            // Untrusted text: bound it before it reaches the log.
            let host: String = host.chars().take(253).collect();
            // Not a network connection, so the network rules do not matter here.
            if port == 80 && policy::normalize(&host).is_ok_and(|h| h == gateway::HOST) {
                return mcp(&d, s).await;
            }
            match connect(&d, &host, port).await {
                Ok(c) => relay(&d, &host, port, s, c).await,
                Err((ip, e)) => {
                    d.log(&host, port, ip, Err(&e));
                    Ok(())
                }
            }
        }
    }
}

async fn mcp(d: &Daemon, guest: VsockStream) -> Result<()> {
    let answer = hyper::service::service_fn(async |r| {
        Ok::<_, std::convert::Infallible>(gateway::handle(&d.name, r, |plugin, tool, ok, reason| d.log_mcp(plugin, tool, ok, reason)).await)
    });
    Ok(hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(Watched(guest, d)), answer).await?)
}

type Denied = (Option<IpAddr>, String);

/// The policy is re-read every time, so edits apply to a running sandbox at once.
fn current_policy(d: &Daemon) -> Result<policy::Compiled, String> {
    Sandbox::load(&d.name).and_then(|s| s.network.compile()).map_err(|e| format!("cannot load policy: {e:#}"))
}

async fn connect(d: &Daemon, host: &str, port: u16) -> Result<TcpStream, Denied> {
    let no = |e: String| (None, e);
    let pol = current_policy(d).map_err(no)?;
    let host_ips = local_ips();
    let mut addrs = vec![];
    if let Ok(ip) = host.parse::<IpAddr>() {
        pol.check_ip(ip, port, false, &host_ips).map_err(|e| (Some(ip), e))?;
        addrs.push(ip);
    } else {
        let name = policy::normalize(host).map_err(|e| no(e.to_string()))?;
        pol.check_name(&name, port).map_err(no)?;
        if name == policy::HOST_ALIAS {
            addrs = vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()];
        } else {
            // Trailing dot: never apply the host's search domains.
            let found = timeout(Duration::from_secs(10), tokio::net::lookup_host((format!("{name}."), port))).await
                .map_err(|_| no("DNS timeout".into()))?.map_err(|e| no(format!("DNS: {e}")))?;
            let mut refused = None;
            for a in found {
                match pol.check_ip(a.ip(), port, true, &host_ips) {
                    Ok(()) => addrs.push(a.ip()),
                    Err(e) => refused = Some((Some(a.ip()), e)),
                }
            }
            if addrs.is_empty() {
                return Err(refused.unwrap_or_else(|| no("DNS: no addresses".into())));
            }
        }
    }
    // Dial exactly the addresses that were checked.
    let mut last = no("no address".into());
    for ip in addrs {
        match timeout(Duration::from_secs(10), TcpStream::connect(SocketAddr::new(ip, port))).await {
            Ok(Ok(c)) => {
                let _ = c.set_nodelay(true);
                d.log(host, port, Some(ip), Ok(()));
                return Ok(c);
            }
            Ok(Err(e)) => last = (Some(ip), format!("connect: {e}")),
            Err(_) => last = (Some(ip), "connect: timeout".into()),
        }
    }
    Err(last)
}

fn local_ips() -> Vec<IpAddr> {
    let Ok(all) = nix::ifaddrs::getifaddrs() else { return vec![] };
    all.filter_map(|i| {
        let a = i.address?;
        a.as_sockaddr_in().map(|s| IpAddr::V4(s.ip())).or_else(|| a.as_sockaddr_in6().map(|s| IpAddr::V6(s.ip())))
    }).collect()
}

/// Copy both ways, checking the TLS server name before anything is forwarded.
async fn relay(d: &Daemon, host: &str, port: u16, guest: VsockStream, remote: TcpStream) -> Result<()> {
    let (mut gr, mut gw) = tokio::io::split(guest);
    let (mut rr, mut rw) = tokio::io::split(Counted(remote, d));
    let up = async {
        let mut head = vec![];
        loop {
            let verdict = match policy::parse_sni(&head) {
                Sni::NeedMore if head.len() < 64 << 10 => {
                    if gr.read_buf(&mut head).await? == 0 {
                        break;
                    }
                    continue;
                }
                Sni::NeedMore => Err("oversized TLS client hello".to_string()),
                // Without a name there is nothing to compare; the address was still vetted.
                Sni::NotTls | Sni::Missing => Ok(()),
                Sni::Name(sni) => {
                    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
                    current_policy(d).and_then(|p| p.check_sni(&sni.chars().take(253).collect::<String>(), &host, port))
                }
            };
            if let Err(e) = verdict {
                d.log(host, port, None, Err(&e));
                if e.starts_with("TLS server name") {
                    let a = d.alarms.lock().unwrap().disguised(Instant::now(), host, &e);
                    d.alert(a);
                }
                bail!("denied");
            }
            break;
        }
        rw.write_all(&head).await?;
        tokio::io::copy(&mut gr, &mut rw).await?;
        rw.shutdown().await?;
        Ok(())
    };
    let down = async {
        tokio::io::copy(&mut rr, &mut gw).await?;
        gw.shutdown().await?;
        Ok(())
    };
    tokio::try_join!(up, down)?;
    Ok(())
}

/// True while a daemon holds the sandbox's lock.
pub fn is_running(run: &Path) -> bool {
    let Ok(f) = fs::OpenOptions::new().write(true).open(run.join("lock")) else { return false };
    nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockSharedNonblock).is_err()
}
