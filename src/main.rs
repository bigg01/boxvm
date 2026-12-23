mod agent;
mod client;
mod config;
mod daemon;
mod k8s;
mod mcp;
mod ops;
mod policy;
mod proto;
mod serve;
mod setup;
mod vmm;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use config::{Mount, Sandbox};
use policy::Action;
use proto::ExecSpec;
use std::fs;
use std::io::{BufRead, Seek};
use std::path::{Path, PathBuf};

/// Local microVM sandboxes with host-enforced network and filesystem policy.
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
struct Cli {
    #[command(flatten)]
    cluster: k8s::ClusterArgs,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a sandbox and run a command (or a shell) in it. Deleted afterwards unless named
    Run {
        #[command(flatten)]
        opts: Create,
        /// Keep the sandbox under this name
        #[arg(long)]
        name: Option<String>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// Create a sandbox without starting it
    Create {
        name: String,
        #[command(flatten)]
        opts: Create,
    },
    /// Run a command in a sandbox, starting it if needed
    Exec {
        name: String,
        /// Run as this user[:group]
        #[arg(short, long)]
        user: Option<String>,
        #[arg(short, long)]
        workdir: Option<String>,
        /// KEY=VALUE, or KEY to copy it from this environment
        #[arg(short, long)]
        env: Vec<String>,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Open a shell in a sandbox, starting it if needed
    Shell { name: String },
    /// Start a sandbox
    Start { name: String },
    /// Shut a sandbox down, keeping its disk
    Stop { name: String },
    /// Delete sandboxes and their disks
    Rm {
        #[arg(required = true)]
        names: Vec<String>,
        /// Stop them first if they are running
        #[arg(short, long)]
        force: bool,
    },
    /// List sandboxes
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Copy a file or directory: one side is SANDBOX:/path. Needs tar in the sandbox
    Cp { source: String, target: String },
    /// Serve the web UI and HTTP API
    Serve {
        #[arg(long, default_value = "127.0.0.1:7777")]
        listen: std::net::SocketAddr,
        /// Exit when standard input closes, for programs that run this as a helper
        #[arg(long)]
        until_stdin_closes: bool,
    },
    /// Serve sandboxes to a coding agent over MCP (stdio)
    Mcp {
        /// Directory the agent may mount [default: the current directory]
        #[arg(long, value_name = "DIR")]
        allow_mount: Vec<PathBuf>,
        /// Network rule the agent may use, or '*' for any [default: package registries and @github]
        #[arg(long = "allow", value_name = "RULE")]
        allow: Vec<String>,
        /// Existing sandbox the agent may use, besides the ones it creates
        #[arg(long, value_name = "NAME")]
        sandbox: Vec<String>,
    },
    /// Show a sandbox's full configuration
    Inspect { name: String },
    /// Show or change what a sandbox may connect to. Applies immediately to new connections
    Net {
        name: String,
        #[command(subcommand)]
        cmd: Option<NetCmd>,
    },
    /// Show the guest console
    Console { name: String },
    /// Fetch or update the guest kernel
    Setup,
    /// Delete cached root disks that no sandbox uses
    Prune,
    #[command(name = "__daemon", hide = true)]
    Daemon { name: String },
    #[command(name = "__pod", hide = true)]
    Pod { name: String },
    #[command(name = "__export", hide = true)]
    Export { dir: PathBuf },
    #[command(name = "__mkfs", hide = true)]
    Mkfs { tree: PathBuf, out: PathBuf },
    #[command(name = "__initrd", hide = true)]
    Initrd { dir: PathBuf },
}

#[derive(Subcommand)]
enum NetCmd {
    /// Add allow rules: host[:port], *.domain, IP, CIDR, host.internal:port or a @preset
    Allow { #[arg(required = true)] rules: Vec<String> },
    /// Add deny rules; these win over allow rules
    Deny { #[arg(required = true)] rules: Vec<String> },
    /// Remove rules
    Remove { #[arg(required = true)] rules: Vec<String> },
    /// What happens when no rule matches
    Default { action: Action },
    /// Show connection attempts
    Log {
        #[arg(short, long)]
        follow: bool,
        /// Only show denied connections
        #[arg(short, long)]
        denied: bool,
        #[arg(long)]
        json: bool,
        /// Start with the last N entries
        #[arg(long, value_name = "N")]
        last: Option<usize>,
    },
    /// List the @presets
    Presets,
}

#[derive(Args)]
struct Create {
    /// Config file [default: ./boxvm.toml if present]
    #[arg(short, long)]
    config: Option<PathBuf>,
    /// Ignore ./boxvm.toml
    #[arg(long, conflicts_with = "config")]
    no_config: bool,
    /// Container image for the root filesystem
    #[arg(short, long)]
    image: Option<String>,
    /// Pull the image even if it is present
    #[arg(long)]
    pull: bool,
    #[arg(long)]
    cpus: Option<u32>,
    /// Memory limit, e.g. 4G
    #[arg(short, long)]
    memory: Option<String>,
    /// Disk size limit, e.g. 20G
    #[arg(long)]
    disk: Option<String>,
    /// Share a directory: host-dir[:guest-dir][:ro]
    #[arg(short = 'v', long = "mount", value_name = "MOUNT")]
    mounts: Vec<String>,
    /// Make a path inside a mount appear empty
    #[arg(long, value_name = "PATH")]
    hide: Vec<String>,
    /// Make a path inside a mount read-only
    #[arg(long, value_name = "PATH")]
    protect: Vec<String>,
    /// Allow connections: host[:port], *.domain, IP, CIDR, host.internal:port or a @preset
    #[arg(short, long, value_name = "RULE")]
    allow: Vec<String>,
    /// Deny connections; wins over --allow
    #[arg(long, value_name = "RULE")]
    deny: Vec<String>,
    /// What to do with connections no rule matches [default: deny]
    #[arg(long, value_name = "ACTION")]
    net: Option<Action>,
    /// Publish a guest port: [bind-address:]host-port[:guest-port]
    #[arg(short, long = "publish", value_name = "PORT")]
    ports: Vec<String>,
    /// KEY=VALUE, or KEY to copy it from this environment
    #[arg(short, long)]
    env: Vec<String>,
    #[arg(short, long)]
    user: Option<String>,
    #[arg(short, long)]
    workdir: Option<String>,
}

fn main() {
    if std::process::id() == 1 && std::env::args_os().next().is_some_and(|a| a == "/init") {
        agent::init();
    }
    let code = match real_main() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("boxvm: {e:#}");
            125
        }
    };
    std::process::exit(code);
}

fn real_main() -> Result<i32> {
    let cli = Cli::parse();
    let be = Backend(cli.cluster.cluster());
    match cli.cmd {
        Cmd::Daemon { name } => daemon::main(&name)?,
        Cmd::Pod { name } => k8s::pod_main(&name)?,
        Cmd::Export { dir } => k8s::export(&dir)?,
        Cmd::Mkfs { tree, out } => setup::make_ext4(&tree, &out)?,
        Cmd::Initrd { dir } => setup::prebuild(&dir)?,
        Cmd::Serve { listen, until_stdin_closes } => serve::main(ops::Ops { cluster: be.0 }, listen, until_stdin_closes)?,
        Cmd::Mcp { allow_mount, allow, sandbox } => mcp::main(ops::Ops { cluster: be.0 }, mcp::Limits::new(allow_mount, allow, sandbox)?)?,
        Cmd::Create { name, opts } => {
            be.create(&name, opts, false)?;
            println!("{name}");
        }
        Cmd::Run { opts, name, command } => {
            let tty = client::interactive();
            if let Some(name) = name {
                be.create(&name, opts, false)?;
                be.start(&name)?;
                return be.exec(&name, tty, ExecArgs { command, ..Default::default() });
            }
            let name = format!("tmp-{:x}", std::process::id());
            let _cleanup = Ephemeral(&be, name.clone());
            // Signals must not skip the cleanup; sessions handle them themselves.
            defer_signals(|| {
                be.create(&name, opts, true)?;
                be.start(&name)
            })?;
            return be.exec(&name, tty, ExecArgs { command, ..Default::default() });
        }
        Cmd::Exec { name, user, workdir, env, command } => {
            be.start(&name)?;
            return be.exec(&name, client::interactive(), ExecArgs { user, workdir, env: parse_env(&env)?, command });
        }
        Cmd::Shell { name } => {
            be.start(&name)?;
            return be.exec(&name, client::interactive(), ExecArgs::default());
        }
        Cmd::Start { name } => be.start(&name)?,
        Cmd::Stop { name } => be.stop(&name)?,
        Cmd::Rm { names, force } => {
            for n in names {
                if !force && be.is_running(&n)? {
                    bail!("sandbox {n} is running; stop it or use --force");
                }
                be.remove(&n)?;
            }
        }
        Cmd::Ls { json } => ls(&be, json)?,
        Cmd::Inspect { name } => println!("{}", serde_json::to_string_pretty(&be.load(&name)?)?),
        Cmd::Net { name, cmd } => return net(&be, &name, cmd),
        Cmd::Cp { source, target } => return cp(&be, &source, &target),
        Cmd::Console { name } => {
            be.load(&name)?;
            if let Some(k) = &be.0 {
                return k.exec(&name, false, &["console".into(), name.clone()]);
            }
            print!("{}", String::from_utf8_lossy(&fs::read(config::sandbox_dir(&name)?.join("console.log")).unwrap_or_default()));
        }
        Cmd::Setup => {
            setup::boot_files(true)?;
        }
        Cmd::Prune => prune()?,
    }
    Ok(0)
}

#[derive(Default)]
struct ExecArgs {
    command: Vec<String>,
    user: Option<String>,
    workdir: Option<String>,
    env: Vec<(String, String)>,
}

/// Where sandboxes run: on this machine, or in a cluster.
struct Backend(Option<k8s::Cluster>);

impl Backend {
    fn create(&self, name: &str, o: Create, ephemeral: bool) -> Result<()> {
        let pull = o.pull;
        let mut sb = define(name, o)?;
        match &self.0 {
            Some(k) => k.create(&sb, ephemeral),
            None => create_local(&mut sb, pull),
        }
    }
    fn load(&self, name: &str) -> Result<Sandbox> {
        match &self.0 {
            Some(k) => k.definition(name),
            None => Sandbox::load(name),
        }
    }
    fn is_running(&self, name: &str) -> Result<bool> {
        match &self.0 {
            Some(k) => k.is_running(name),
            None => {
                Sandbox::load(name)?;
                Ok(daemon::is_running(&config::runtime_dir(name)?))
            }
        }
    }
    fn start(&self, name: &str) -> Result<()> {
        match &self.0 {
            Some(k) => k.start(name),
            None => {
                Sandbox::load(name)?;
                client::start(name)
            }
        }
    }
    fn stop(&self, name: &str) -> Result<()> {
        match &self.0 {
            Some(k) => k.stop(name),
            None => {
                Sandbox::load(name)?;
                client::stop(name)
            }
        }
    }
    fn remove(&self, name: &str) -> Result<()> {
        match &self.0 {
            Some(k) => k.remove(name),
            None => {
                Sandbox::load(name)?;
                client::stop(name)?;
                remove_local(name)
            }
        }
    }
    fn exec(&self, name: &str, tty: bool, a: ExecArgs) -> Result<i32> {
        if let Some(k) = &self.0 {
            return k.exec_wait(name, tty, &pod_exec_args(name, a));
        }
        let sb = Sandbox::load(name)?;
        let mut env = sb.env;
        if tty {
            env.push(("TERM".into(), std::env::var("TERM").unwrap_or("xterm-256color".into())));
        }
        env.extend(a.env);
        client::exec(name, ExecSpec { argv: a.command, env, cwd: a.workdir.or(sb.workdir), user: a.user.or(sb.user), tty, rows: 0, cols: 0 })
    }
}

fn pod_exec_args(name: &str, a: ExecArgs) -> Vec<String> {
    if a.command.is_empty() {
        return vec!["shell".into(), name.into()];
    }
    let mut v = vec!["exec".to_string(), name.into()];
    v.extend(a.user.map(|u| format!("--user={u}")));
    v.extend(a.workdir.map(|w| format!("--workdir={w}")));
    v.extend(a.env.into_iter().map(|(k, x)| format!("--env={k}={x}")));
    v.push("--".into());
    v.extend(a.command);
    v
}

struct Ephemeral<'a>(&'a Backend, String);

impl Drop for Ephemeral<'_> {
    fn drop(&mut self) {
        // If creation failed there may be nothing to clean up.
        if self.0.load(&self.1).is_ok() {
            if let Err(e) = self.0.remove(&self.1) {
                eprintln!("boxvm: could not clean up {}: {e:#}", self.1);
            }
        }
    }
}

/// Defer Ctrl-C until the sandbox exists far enough to be cleaned up.
fn defer_signals<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    use nix::sys::signal::{SigSet, Signal};
    let mut set = SigSet::empty();
    set.add(Signal::SIGINT);
    set.add(Signal::SIGTERM);
    let old = set.thread_swap_mask(nix::sys::signal::SigmaskHow::SIG_BLOCK)?;
    let r = f();
    let mut pending: libc::sigset_t = unsafe { std::mem::zeroed() };
    let hit = unsafe {
        libc::sigpending(&mut pending);
        libc::sigismember(&pending, libc::SIGINT) == 1 || libc::sigismember(&pending, libc::SIGTERM) == 1
    };
    if hit {
        let _ = set.wait();
    }
    old.thread_set_mask()?;
    let r = r?;
    if hit {
        bail!("interrupted");
    }
    Ok(r)
}

fn parse_env(v: &[String]) -> Result<Vec<(String, String)>> {
    v.iter().map(|e| match e.split_once('=') {
        Some((k, v)) if !k.is_empty() => Ok((k.to_string(), v.to_string())),
        Some(_) => bail!("invalid environment variable {e:?}"),
        None => Ok((e.clone(), std::env::var(e).with_context(|| format!("environment variable {e} is not set"))?)),
    }).collect()
}

/// Combine config file and options into a definition, without touching the image.
fn define(name: &str, o: Create) -> Result<Sandbox> {
    config::valid_name(name)?;
    let cwd = std::env::current_dir()?;
    let default = cwd.join("boxvm.toml");
    let path = o.config.or_else(|| (!o.no_config && default.exists()).then_some(default));
    let (file, base) = match &path {
        Some(p) => {
            let text = fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
            let f: config::FileConfig = toml::from_str(&text).with_context(|| format!("in {}", p.display()))?;
            (f, p.canonicalize()?.parent().unwrap().to_path_buf())
        }
        None => Default::default(),
    };

    let mut mounts: Vec<Mount> = vec![];
    for (list, base) in [(&file.mounts, &base), (&o.mounts, &cwd)] {
        for m in list {
            let m = config::parse_mount(m, base)?;
            mounts.retain(|x| x.target != m.target); // the command line wins
            mounts.push(m);
        }
    }
    // Parents before children, so that nested targets stay visible.
    mounts.sort_by_key(|m| Path::new(&m.target).components().count());
    if mounts.len() > 16 {
        bail!("at most 16 mounts are supported");
    }
    let paths = |a: &[String], b: &[String]| -> Result<Vec<PathBuf>> {
        a.iter().map(|p| config::resolve(p, &base)).chain(b.iter().map(|p| config::resolve(p, &cwd))).collect()
    };
    config::attach_paths(&mut mounts, &paths(&file.hide, &o.hide)?, &paths(&file.protect, &o.protect)?)?;
    if !mounts.is_empty() {
        config::guard_state(&mut mounts, &config::data_dir()?.canonicalize()?)?;
    }

    let mut network = file.network;
    network.allow.extend(o.allow);
    network.deny.extend(o.deny);
    network.default = o.net.unwrap_or(network.default);
    network.compile()?;

    let image_name = o.image.or(file.image).unwrap_or_else(|| config::DEFAULT_IMAGE.into());
    let host_cpus = std::thread::available_parallelism()?.get() as u32;
    let cpus = o.cpus.or(file.cpus).unwrap_or(host_cpus.min(4));
    if cpus == 0 || cpus > host_cpus {
        bail!("cpus must be between 1 and {host_cpus}");
    }
    let memory_mib = config::parse_size_mib(&o.memory.or(file.memory).unwrap_or("2G".into()))?;
    if memory_mib < 128 {
        bail!("a sandbox needs at least 128M of memory");
    }
    let disk_mib = config::parse_size_mib(&o.disk.or(file.disk).unwrap_or("20G".into()))?;
    let ports = file.ports.iter().chain(&o.ports).map(|p| config::parse_port(p)).collect::<Result<_>>()?;

    let mut env: Vec<(String, String)> = file.env.into_iter().collect();
    env.extend(parse_env(&o.env)?);
    let workdir = o.workdir.or(file.workdir).or_else(|| mounts.first().map(|m| m.target.clone()));
    Ok(Sandbox {
        name: name.into(),
        image: image_name,
        cpus,
        memory_mib,
        disk_mib,
        user: o.user.or(file.user),
        workdir,
        env,
        mounts,
        ports,
        network,
    })
}

fn create_local(sb: &mut Sandbox, pull: bool) -> Result<()> {
    let name = &sb.name;
    let dir = config::sandbox_dir(name)?;
    if dir.exists() {
        bail!("sandbox {name} already exists; use `boxvm exec {name} -- ...` or `boxvm rm {name}`");
    }
    let image = setup::image(&sb.image, pull)?;
    let mut env: Vec<(String, String)> = image.config.env.iter().filter_map(|e| e.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
    env.append(&mut sb.env);
    sb.env = env;
    let nonempty = |s: String| (!s.is_empty()).then_some(s);
    sb.user = sb.user.take().or(nonempty(image.config.user));
    sb.workdir = sb.workdir.take().or(nonempty(image.config.working_dir));
    config::private_dir(dir.clone())?;
    let r = setup::create_disk(&image.disk, &dir.join("disk.qcow2"), sb.disk_mib)
        .and_then(|_| Ok(fs::write(dir.join("base"), image.disk.to_str().context("state path is not UTF-8")?)?))
        .and_then(|_| sb.save());
    if r.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    r
}

fn remove_local(name: &str) -> Result<()> {
    let dir = config::sandbox_dir(name)?;
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    let _ = fs::remove_dir_all(config::runtime_dir(name)?);
    Ok(())
}

fn sandboxes(be: &Backend) -> Result<Vec<(Sandbox, String)>> {
    let mut v = match &be.0 {
        Some(k) => k.list()?,
        None => {
            let mut v = vec![];
            if let Ok(d) = fs::read_dir(config::data_dir()?.join("sandboxes")) {
                for e in d.flatten() {
                    let Some(s) = e.file_name().to_str().and_then(|n| Sandbox::load(n).ok()) else { continue };
                    let run = daemon::is_running(&config::runtime_dir(&s.name)?);
                    v.push((s, if run { "running" } else { "stopped" }.to_string()));
                }
            }
            v
        }
    };
    v.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    Ok(v)
}

fn ls(be: &Backend, json: bool) -> Result<()> {
    let all = sandboxes(be)?;
    if json {
        // No environment variables here: they may hold secrets.
        let v: Vec<_> = all.iter().map(|(s, st)| serde_json::json!({
            "name": s.name, "status": st, "image": s.image, "cpus": s.cpus, "memory_mib": s.memory_mib, "disk_mib": s.disk_mib,
            "mounts": s.mounts, "ports": s.ports, "network": s.network,
        })).collect();
        println!("{}", serde_json::to_string(&v)?);
        return Ok(());
    }
    println!("{:<20} {:<8} {:>4} {:>7} {:<8} IMAGE", "NAME", "STATUS", "CPUS", "MEMORY", "NETWORK");
    for (s, status) in all {
        let net = match s.network.default {
            Action::Allow => "open",
            Action::Deny if s.network.allow.is_empty() => "none",
            Action::Deny => "limited",
        };
        println!("{:<20} {status:<8} {:>4} {:>6}M {net:<8} {}", s.name, s.cpus, s.memory_mib, s.image);
    }
    Ok(())
}

fn edit_policy(p: &mut policy::Policy, cmd: &NetCmd) -> Result<()> {
    let add = |list: &mut Vec<String>, rules: &[String]| {
        for r in rules {
            if !list.contains(r) {
                list.push(r.clone());
            }
        }
    };
    match cmd {
        NetCmd::Allow { rules } => add(&mut p.allow, rules),
        NetCmd::Deny { rules } => add(&mut p.deny, rules),
        NetCmd::Default { action } => p.default = *action,
        NetCmd::Remove { rules } => {
            if let Some(r) = rules.iter().find(|r| !p.allow.contains(r) && !p.deny.contains(r)) {
                bail!("no rule {r:?}");
            }
            p.allow.retain(|r| !rules.contains(r));
            p.deny.retain(|r| !rules.contains(r));
        }
        NetCmd::Log { .. } | NetCmd::Presets => unreachable!(),
    }
    p.compile()?;
    Ok(())
}

fn net(be: &Backend, name: &str, cmd: Option<NetCmd>) -> Result<i32> {
    match cmd {
        Some(NetCmd::Presets) => {
            for (n, h) in policy::PRESETS {
                println!("{n:<12} {}", h.join(" "));
            }
        }
        None => print!("{}", toml::to_string(&be.load(name)?.network)?),
        Some(NetCmd::Log { follow, denied, json, last }) => {
            be.load(name)?;
            if let Some(k) = &be.0 {
                let mut a = vec!["net".to_string(), name.into(), "log".into()];
                a.extend([(follow, "--follow"), (denied, "--denied"), (json, "--json")].iter().filter(|f| f.0).map(|f| f.1.to_string()));
                a.extend(last.map(|n| format!("--last={n}")));
                return k.exec(name, false, &a);
            }
            net_log(name, follow, denied, json, last)?;
        }
        Some(cmd) => match &be.0 {
            Some(k) => {
                let (verb, rules) = match &cmd {
                    NetCmd::Allow { rules } => ("allow", rules.clone()),
                    NetCmd::Deny { rules } => ("deny", rules.clone()),
                    NetCmd::Remove { rules } => ("remove", rules.clone()),
                    NetCmd::Default { action } => ("default", vec![if *action == Action::Allow { "allow" } else { "deny" }.into()]),
                    _ => unreachable!(),
                };
                let args = [vec!["net".into(), name.into(), verb.into(), "--".into()], rules].concat();
                k.edit(name, &args, |sb| edit_policy(&mut sb.network, &cmd))?;
            }
            None => {
                Sandbox::load(name)?;
                let _lock = setup::lock(&config::sandbox_dir(name)?.join("edit.lock"))?;
                let mut sb = Sandbox::load(name)?;
                edit_policy(&mut sb.network, &cmd)?;
                sb.save()?;
            }
        },
    }
    Ok(0)
}

fn net_log(name: &str, follow: bool, denied: bool, json: bool, last: Option<usize>) -> Result<()> {
    let path = config::sandbox_dir(name)?.join("net.log");
    let show = |line: &str| {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        if denied && s("verdict") != "deny" {
            return;
        }
        if json {
            println!("{v}");
            return;
        }
        // The host name comes from the guest: never print control characters.
        let ip = Some(s("ip")).filter(|i| *i != s("host")).unwrap_or_default();
        let detail = [ip, s("reason").escape_debug().to_string()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  ");
        println!("{} {:<5} {}:{}  {detail}", s("time"), s("verdict"), s("host").escape_debug(), v["port"]);
    };
    let mut pos = 0;
    if let (Some(n), Ok(text)) = (last, fs::read_to_string(&path)) {
        let skip = text.lines().count().saturating_sub(n);
        pos = text.split_inclusive('\n').take(skip).map(|l| l.len() as u64).sum();
    }
    loop {
        if let Ok(mut f) = fs::File::open(&path) {
            if f.metadata()?.len() < pos {
                pos = 0; // rotated
            }
            f.seek(std::io::SeekFrom::Start(pos))?;
            let mut r = std::io::BufReader::new(f);
            let mut line = String::new();
            while r.read_line(&mut line)? > 0 && line.ends_with('\n') {
                pos += line.len() as u64;
                show(line.trim_end());
                line.clear();
            }
        }
        if !follow {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

/// `tar` on both ends of an exec session. GNU tar refuses to write outside the
/// target directory, so a hostile sandbox cannot plant files elsewhere.
fn cp(be: &Backend, source: &str, target: &str) -> Result<i32> {
    use std::process::{Command, Stdio};
    let remote = |s: &str| s.split_once(':').filter(|(n, p)| config::valid_name(n).is_ok() && p.starts_with('/')).map(|(n, p)| (n.to_string(), p.to_string()));
    let ops = ops::Ops { cluster: be.0.clone() };
    let split = |p: &str| -> Result<(String, String)> {
        let q = Path::new(p);
        let name = q.file_name().and_then(|n| n.to_str()).with_context(|| format!("cannot copy {p:?}"))?;
        Ok((q.parent().filter(|d| !d.as_os_str().is_empty()).map_or(".".into(), |d| d.display().to_string()), name.to_string()))
    };
    let in_box = |name: &str, script: &str, args: &[&str]| {
        let mut a: Vec<String> = ["exec", name, "--workdir=/", "--", "sh", "-c", script, "sh"].map(String::from).to_vec();
        a.extend(args.iter().map(|s| s.to_string()));
        ops.command(&a)
    };
    let (mut from, mut to) = match (remote(source), remote(target)) {
        (None, Some((name, dst))) => {
            let src = Path::new(source).canonicalize().with_context(|| format!("resolving {source}"))?;
            let (dir, base) = split(src.to_str().context("path is not UTF-8")?)?;
            be.start(&name)?;
            let mut tar = Command::new("tar");
            tar.args(["-c", "-C", &dir, "--", &base]);
            (tar, in_box(&name, r#"mkdir -p "$1" && tar -x -o -C "$1""#, &[&dst])?)
        }
        (Some((name, src)), None) => {
            let (dir, base) = split(&src)?;
            be.start(&name)?;
            fs::create_dir_all(target)?;
            let mut tar = Command::new("tar");
            tar.args(["-x", "--no-same-owner", "--no-same-permissions", "--delay-directory-restore", "-C", target]);
            (in_box(&name, r#"tar -c -C "$1" -- "$2""#, &[&dir, &base])?, tar)
        }
        _ => bail!("exactly one side must be SANDBOX:/absolute/path; the target is the directory to copy into"),
    };
    let mut a = from.stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let b = to.stdin(a.stdout.take().unwrap()).status()?;
    let a = a.wait()?;
    if !a.success() || !b.success() {
        bail!("copying failed");
    }
    Ok(0)
}

fn prune() -> Result<()> {
    let data = config::data_dir()?;
    let mut used = vec![];
    if let Ok(d) = fs::read_dir(data.join("sandboxes")) {
        for e in d.flatten() {
            used.extend(fs::read_to_string(e.path().join("base")).map(PathBuf::from));
        }
    }
    let Ok(d) = fs::read_dir(data.join("images")) else { return Ok(()) };
    for e in d.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "ext4" || x == "tmp") && !used.contains(&p) {
            fs::remove_file(&p)?;
            println!("removed {}", p.display());
        }
    }
    Ok(())
}
