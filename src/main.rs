mod agent;
mod claude;
mod client;
mod clone;
mod code;
mod config;
mod daemon;
mod host;
mod k8s;
mod manage;
mod mcp;
mod ops;
mod place;
mod policy;
mod gateway;
mod preset;
mod profile;
mod proto;
mod serve;
mod setup;
mod tmux;
mod tui;
mod vmm;
mod watch;

use anyhow::{bail, Context, Result};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use config::{Mount, Sandbox};
use place::Place;
use policy::Action;
use proto::ExecSpec;
use std::fs;
use std::io::{BufRead, Seek};
use std::path::{Path, PathBuf};

const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "\nCreated by ", env!("CARGO_PKG_AUTHORS"), ", https://github.com/bigg01/boxvm");

/// Local microVM sandboxes with host-enforced network and filesystem policy.
#[derive(Parser)]
#[command(version = VERSION, propagate_version = true, arg_required_else_help = true)]
struct Cli {
    #[command(flatten)]
    cluster: k8s::ClusterArgs,
    /// Run sandboxes on this remote machine; see `boxvm host`
    #[arg(long, value_name = "NAME", env = "BOXVM_HOST")]
    host: Option<String>,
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
    /// Create a sandbox. Starts it only for --clone
    Create {
        name: String,
        #[command(flatten)]
        opts: Create,
    },
    /// Print the settings of a sandbox as a boxvm.toml, to create another one like it with -c
    #[command(name = "export")]
    Settings {
        name: String,
        /// Include the values of variables set with -e, which may be secret
        #[arg(long)]
        with_env: bool,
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
        /// Run it in the background, print its number and return; see `boxvm jobs`
        #[arg(short, long)]
        detach: bool,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// List what runs in the background, started with `exec --detach`
    Jobs {
        name: String,
        #[command(subcommand)]
        cmd: Option<JobsCmd>,
    },
    /// Copy a sandbox with its disk and settings, except published ports. Does not start it
    Fork {
        source: String,
        name: String,
        /// Copy this snapshot instead of the present disk
        #[arg(long, value_name = "SNAPSHOT")]
        snapshot: Option<String>,
        /// If it is running, stop it for that and start it again, which ends its programs
        #[arg(long)]
        restart: bool,
    },
    /// Save the disk of a sandbox, or go back to a saved one
    Snapshot {
        name: String,
        #[command(subcommand)]
        cmd: Option<SnapshotCmd>,
    },
    /// Give a stopped sandbox another name
    Rename { name: String, new: String },
    /// Change ports, shared directories and variables. All but variables apply at the next start
    Set {
        name: String,
        #[command(flatten)]
        change: Change,
    },
    /// Open a shell in a sandbox, starting it if needed
    Shell {
        name: String,
        /// Use tmux, installing it if needed: the session goes on when you leave, and this comes back to it
        #[arg(long)]
        tmux: bool,
    },
    /// Open shells of several sandboxes side by side in tmux, or come back to them
    Tmux {
        /// [default: all that are running]
        names: Vec<String>,
    },
    /// Run Claude Code on the current directory in a sandbox, creating it if needed
    #[command(after_help = "Arguments for Claude Code go after `--`, such as: boxvm claude -- --continue\nA new sandbox uses the profile `claude`. With --k8s or --host it gets a copy of the directory.")]
    Claude {
        /// Sandbox [default: claude- and the name of the current directory]
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        opts: Create,
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Open a sandbox in VS Code or VSCodium, creating it for the current directory if needed
    #[command(after_help = "A new sandbox is set up from boxvm.toml, or else from devcontainer.json, and shares the\ncurrent directory. With --k8s it gets a copy instead.")]
    Code {
        /// Sandbox [default: named after the current directory]
        name: Option<String>,
        /// [default: the first one installed]
        #[arg(long)]
        editor: Option<code::Editor>,
        #[command(flatten)]
        opts: Create,
    },
    /// Start a sandbox
    Start { name: String },
    /// Shut a sandbox down, keeping its disk
    Stop {
        #[arg(required_unless_present = "all")]
        names: Vec<String>,
        /// All that are running
        #[arg(long, conflicts_with = "names")]
        all: bool,
    },
    /// Show or change after how long without activity a sandbox stops. Applies at once
    Idle {
        name: String,
        /// Such as 30m or 2h, or `never`
        time: Option<String>,
    },
    /// Change the CPUs, memory and disk of a sandbox. Applies when it starts the next time
    Resize {
        name: String,
        #[arg(long, required_unless_present_any = ["memory", "disk"])]
        cpus: Option<u32>,
        /// Disk size limit, e.g. 40G. It can only grow
        #[arg(long)]
        disk: Option<String>,
        /// Memory limit, e.g. 4G
        #[arg(short, long)]
        memory: Option<String>,
        /// If it is running, stop it and start it again, which ends its programs
        #[arg(long)]
        restart: bool,
    },
    /// Delete sandboxes and their disks
    Rm {
        #[arg(required_unless_present = "all")]
        names: Vec<String>,
        /// Stop them first if they are running
        #[arg(short, long)]
        force: bool,
        /// All sandboxes, also running ones. Asks first
        #[arg(long, conflicts_with = "names")]
        all: bool,
        /// Do not ask
        #[arg(short, long, requires = "all")]
        yes: bool,
    },
    /// List sandboxes
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Copy a file or directory: one side is SANDBOX:/path. Needs tar in the sandbox
    Cp { source: String, target: String },
    /// Show how much CPU, memory, disk and network running sandboxes use
    Stats {
        /// [default: all that are running]
        names: Vec<String>,
        /// Also has the last ten minutes
        #[arg(long)]
        json: bool,
    },
    /// Show warnings about unusual behavior, such as many refused connections or a large upload
    Watch(watch::Args),
    /// Manage sandboxes in a full-screen terminal interface
    Tui,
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
    /// List MCP plugins, or choose which ones a sandbox may use. Applies immediately
    Mcps {
        /// Sandbox
        name: Option<String>,
        /// Ask the server of this plugin which tools it has
        #[arg(long, value_name = "PLUGIN", conflicts_with = "name")]
        tools: Option<String>,
        /// For the list of plugins
        #[arg(long, conflicts_with_all = ["name", "tools"])]
        json: bool,
        #[command(subcommand)]
        cmd: Option<McpsCmd>,
    },
    /// List permission profiles, or add your own
    #[command(visible_alias = "template")]
    Profile {
        #[command(subcommand)]
        cmd: Option<ProfileCmd>,
    },
    /// Show the guest console
    Console { name: String },
    /// Fetch or update the guest kernel
    Setup,
    /// Delete cached root disks that no sandbox uses
    Prune,
    /// Print the completion script for your shell, such as: source <(boxvm completion bash)
    Completion { shell: clap_complete::Shell },
    /// Manage remote machines that run sandboxes: your own, or created at a cloud provider
    Host {
        #[command(subcommand)]
        cmd: HostCmd,
    },
    /// Create from a complete definition on standard input
    #[command(name = "__create", hide = true)]
    CreateRaw {
        #[arg(long)]
        pull: bool,
    },
    #[command(name = "__list", hide = true)]
    ListRaw,
    #[command(name = "__daemon", hide = true)]
    Daemon { name: String },
    #[command(name = "__ssh", hide = true)]
    Ssh { host: String },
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
enum JobsCmd {
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Print what a job wrote, at least the last 8 MiB
    Logs {
        id: u64,
        /// Go on until it ends
        #[arg(short, long)]
        follow: bool,
    },
    /// End a job
    Stop { id: u64 },
}

#[derive(Subcommand)]
enum SnapshotCmd {
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Save the disk under this name. The sandbox must be stopped
    Create {
        #[arg(value_name = "SNAPSHOT")]
        tag: String,
        /// If it is running, stop it for that and start it again, which ends its programs
        #[arg(long)]
        restart: bool,
    },
    /// Replace the disk with a saved one. What it has now is lost; settings stay as they are
    Restore {
        #[arg(value_name = "SNAPSHOT")]
        tag: String,
        /// If it is running, stop it for that and start it again, which ends its programs
        #[arg(long)]
        restart: bool,
    },
    /// Delete a snapshot
    Rm {
        #[arg(value_name = "SNAPSHOT")]
        tag: String,
    },
}

#[derive(Args)]
struct Change {
    /// Publish a guest port: [bind-address:]host-port[:guest-port]
    #[arg(short, long = "publish", value_name = "PORT")]
    ports: Vec<String>,
    /// Stop publishing this host port
    #[arg(long, value_name = "HOST-PORT")]
    unpublish: Vec<u16>,
    /// Share a directory: host-dir[:guest-dir][:ro]
    #[arg(short = 'v', long = "mount", value_name = "MOUNT")]
    mounts: Vec<String>,
    /// Stop sharing the directory at this path in the sandbox
    #[arg(long, value_name = "GUEST-DIR")]
    unmount: Vec<String>,
    /// Make a path inside a directory of --mount appear empty
    #[arg(long, value_name = "PATH")]
    hide: Vec<String>,
    /// Make a path inside a directory of --mount read-only
    #[arg(long, value_name = "PATH")]
    protect: Vec<String>,
    /// KEY=VALUE, or KEY to copy it from this environment. For commands from now on
    #[arg(short, long)]
    env: Vec<String>,
    /// Remove a variable that was set with -e
    #[arg(long, value_name = "KEY")]
    unset_env: Vec<String>,
    /// If it is running, stop it and start it again, which ends its programs
    #[arg(long)]
    restart: bool,
}

impl Change {
    fn is_empty(&self) -> bool {
        [&self.ports, &self.mounts, &self.unmount, &self.hide, &self.protect, &self.env, &self.unset_env].iter().all(|l| l.is_empty()) && self.unpublish.is_empty()
    }
}

#[derive(Subcommand)]
enum McpsCmd {
    /// Let the sandbox use these plugins
    Allow { #[arg(required = true)] plugins: Vec<String> },
    /// Stop that
    Remove { #[arg(required = true)] plugins: Vec<String> },
    /// Show which tools were used or refused
    Log {
        #[arg(short, long)]
        follow: bool,
        /// Only show refused ones
        #[arg(short, long)]
        denied: bool,
        #[arg(long)]
        json: bool,
        /// Start with the last N entries
        #[arg(long, value_name = "N")]
        last: Option<usize>,
    },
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

#[derive(Subcommand)]
enum HostCmd {
    /// List machines
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Use a Linux machine you already have. Installs boxvm and what it needs there
    Add {
        name: String,
        /// [USER@]ADDRESS[:PORT]; the user needs sudo, or is root
        target: String,
        /// The machine is prepared already, so USER needs no sudo and runs the sandboxes
        #[arg(long)]
        prepared: bool,
    },
    /// Create a machine at a provider and install boxvm on it. This usually costs money
    Create {
        name: String,
        /// See `boxvm host providers`
        #[arg(short, long)]
        provider: String,
        #[arg(short, long = "option", value_name = "KEY=VALUE")]
        options: Vec<String>,
        /// Do not ask
        #[arg(short, long)]
        yes: bool,
    },
    /// List providers and their options
    Providers {
        #[arg(long)]
        json: bool,
    },
    /// Turn a machine on
    Start { name: String },
    /// Turn a machine off, with all its sandboxes
    Stop { name: String },
    /// Delete a machine that boxvm created, or forget one you added
    Rm {
        name: String,
        /// Do not ask
        #[arg(short, long)]
        yes: bool,
    },
    /// Update boxvm on a machine, or finish a setup that failed
    Setup { name: String },
}

#[derive(Subcommand)]
enum ProfileCmd {
    /// List profiles
    Ls,
    /// Print a profile
    Show { name: String },
    /// Create a profile of your own and print where it is
    New {
        name: String,
        /// Profile to build on
        #[arg(long, value_name = "NAME")]
        from: Option<String>,
    },
}

#[derive(Args, Default, PartialEq)]
struct Create {
    /// Settings file, or - to read it from the input [default: ./boxvm.toml if present]
    #[arg(short, long)]
    config: Option<PathBuf>,
    /// Ignore ./boxvm.toml
    #[arg(long, conflicts_with = "config")]
    no_config: bool,
    /// Template to start from, such as `claude`; see `boxvm profile`
    #[arg(long, visible_alias = "template", value_name = "NAME")]
    profile: Option<String>,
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
    /// Stop after this long without activity, e.g. 30m or 2h, or `never` [default: 15m]
    #[arg(long, value_name = "TIME")]
    idle_timeout: Option<String>,
    /// Start with a git repository: https://HOST/PATH, or OWNER/REPO on GitHub. Allows its host
    #[arg(long, value_name = "REPOSITORY")]
    clone: Option<String>,
    /// Branch or tag to clone [default: that of the repository]
    #[arg(long)]
    branch: Option<String>,
    /// Clone only the last N commits
    #[arg(long, value_name = "N")]
    depth: Option<u32>,
    /// Where to clone to [default: /work/REPOSITORY]
    #[arg(long, value_name = "PATH")]
    clone_dir: Option<String>,
    /// Let it use the allowed tools of this MCP plugin; see `boxvm mcps`
    #[arg(long, value_name = "PLUGIN")]
    mcp: Vec<String>,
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

/// kubectl runs a program called `kubectl-boxvm` as `kubectl boxvm`.
fn parse(args: Vec<std::ffi::OsString>) -> Cli {
    let plugin = args.first().and_then(|a| Path::new(a).file_name()).is_some_and(|n| n == "kubectl-boxvm");
    let mut cmd = Cli::command();
    if plugin {
        cmd = cmd.bin_name("kubectl boxvm");
    }
    let mut cli = Cli::from_arg_matches(&cmd.get_matches_from(args)).unwrap_or_else(|e| e.exit());
    if plugin {
        cli.cluster.force();
    }
    cli
}

fn real_main() -> Result<i32> {
    let cli = parse(std::env::args_os().collect());
    if std::env::var_os("BOXVM_REMOTE").is_some() && matches!(cli.cmd, Cmd::Exec { .. } | Cmd::Shell { .. } | Cmd::Ssh { .. }) {
        client::exit_with_reader();
    }
    let host = cli.host.filter(|h| !h.is_empty());
    let be = Backend(match (host, cli.cluster.cluster()) {
        (Some(_), Some(_)) => bail!("choose either --host or --k8s"),
        // `host` commands name their machine themselves.
        (Some(h), None) if !matches!(cli.cmd, Cmd::Host { .. }) => Some(Place::Host(host::Host::load(&h)?)),
        (_, k) => k.map(Place::K8s),
    });
    match cli.cmd {
        Cmd::Daemon { name } => daemon::main(&name)?,
        Cmd::Pod { name } => k8s::pod_main(&name)?,
        Cmd::Export { dir } => k8s::export(&dir)?,
        Cmd::Mkfs { tree, out } => setup::make_ext4(&tree, &out)?,
        Cmd::Initrd { dir } => setup::prebuild(&dir)?,
        Cmd::Completion { shell } => {
            // Into memory first: a closed pipe would make the generator panic.
            let mut b = vec![];
            clap_complete::generate(shell, &mut Cli::command(), "boxvm", &mut b);
            std::io::Write::write_all(&mut std::io::stdout(), &b)?;
        }
        Cmd::Host { cmd } => host_cmd(cmd)?,
        Cmd::CreateRaw { pull } => {
            let mut sb: Sandbox = serde_json::from_reader(std::io::stdin()).context("reading the definition")?;
            config::valid_name(&sb.name)?;
            if !sb.mounts.is_empty() {
                bail!("shared directories are not supported here");
            }
            // The client does not know how large this machine is.
            sb.cpus = sb.cpus.clamp(1, std::thread::available_parallelism()?.get() as u32);
            create_local(&mut sb, pull)?;
        }
        Cmd::ListRaw => println!("{}", serde_json::to_string(&sandboxes(&be)?)?),
        Cmd::Tui => return tui::main(ops::Ops { cluster: be.0 }),
        Cmd::Serve { listen, until_stdin_closes } => serve::main(ops::Ops { cluster: be.0 }, listen, until_stdin_closes)?,
        Cmd::Mcp { allow_mount, allow, sandbox } => mcp::main(ops::Ops { cluster: be.0 }, mcp::Limits::new(allow_mount, allow, sandbox)?)?,
        Cmd::Create { name, opts } => {
            defer_signals(|| be.create(&name, opts, false))?;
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
        Cmd::Exec { name, user, workdir, env, detach, command } => {
            be.start(&name)?;
            if detach {
                return be.detach(&name, ExecArgs { user, workdir, env: parse_env(&env)?, command });
            }
            return be.exec(&name, client::interactive(), ExecArgs { user, workdir, env: parse_env(&env)?, command });
        }
        Cmd::Shell { name, tmux } => {
            be.start(&name)?;
            let command = if tmux { code::tmux(&be, &name)? } else { vec![] };
            return be.exec(&name, client::interactive(), ExecArgs { command, ..Default::default() });
        }
        Cmd::Jobs { name, cmd } => return manage::jobs(&be, &name, cmd.unwrap_or(JobsCmd::Ls { json: false })),
        Cmd::Fork { source, name, snapshot, restart } => return manage::fork(&be, &source, &name, snapshot, restart),
        Cmd::Snapshot { name, cmd } => return manage::snapshot(&be, &name, cmd.unwrap_or(SnapshotCmd::Ls { json: false })),
        Cmd::Rename { name, new } => return manage::rename(&be, &name, &new),
        Cmd::Set { name, change } => manage::set(&be, &name, change)?,
        Cmd::Tmux { names } => return tmux::main(&be, names),
        Cmd::Claude { name, opts, args } => return claude::main(&be, name, opts, args),
        Cmd::Code { name, editor, opts } => return code::main(&be, name, editor, opts),
        Cmd::Ssh { host } => return code::proxy(&be, &host),
        Cmd::Start { name } => be.start(&name)?,
        Cmd::Stop { names, all } => {
            let names = if all { sandboxes(&be)?.into_iter().filter(|(_, st)| *st != "stopped").map(|(s, _)| s.name).collect() } else { names };
            each(&names, |n| be.stop(n))?;
        }
        Cmd::Idle { name, time } => idle(&be, &name, time)?,
        Cmd::Resize { name, cpus, memory, disk, restart } => resize(&be, &name, cpus, memory, disk, restart)?,
        Cmd::Rm { all: true, yes, .. } => {
            let names: Vec<_> = sandboxes(&be)?.into_iter().map(|(s, _)| s.name).collect();
            if names.is_empty() {
                return Ok(0);
            }
            if !yes {
                eprintln!("{}", names.join("\n"));
                ask(&format!("Delete these {} sandboxes{} and everything on their disks?", names.len(), be.0.as_ref().map(|p| format!(" of{}", p.flag())).unwrap_or_default()))?;
            }
            each(&names, |n| be.remove(n))?;
        }
        Cmd::Rm { names, force, .. } => {
            for n in names {
                if !force && be.is_running(&n)? {
                    bail!("sandbox {n} is running; stop it or use --force");
                }
                be.remove(&n)?;
            }
        }
        Cmd::Ls { json } => ls(&be, json)?,
        Cmd::Stats { names, json } => stats(&be, names, json)?,
        Cmd::Watch(a) => return watch::main(&be, a),
        Cmd::Inspect { name } => println!("{}", serde_json::to_string_pretty(&be.load(&name)?)?),
        Cmd::Settings { name, with_env } => print!("{}", config::export(&be.load(&name)?, with_env)?),
        Cmd::Net { name, cmd } => return net(&be, &name, cmd),
        Cmd::Mcps { name, tools, json, cmd } => mcps(&be, name, tools, json, cmd)?,
        Cmd::Cp { source, target } => return cp(&be, &source, &target),
        Cmd::Profile { cmd } => match cmd.unwrap_or(ProfileCmd::Ls) {
            ProfileCmd::Ls => profile::list()?,
            ProfileCmd::Show { name } => print!("{}", profile::text(&name)?),
            ProfileCmd::New { name, from } => profile::new(&name, from)?,
        },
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
        Cmd::Prune => match &be.0 {
            None => prune()?,
            Some(Place::K8s(_)) => bail!("there are no image disks to delete on Kubernetes"),
            Some(p) => return p.exec_wait("", false, &["prune".into()]),
        },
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

/// Goes on after a failure, and then fails with all of them.
fn each(names: &[String], f: impl Fn(&str) -> Result<()>) -> Result<()> {
    let failed: Vec<_> = names.iter().filter_map(|n| f(n).err().map(|e| format!("{n}: {e:#}"))).collect();
    if !failed.is_empty() {
        bail!("{}", failed.join("\n"));
    }
    Ok(())
}

fn ask(question: &str) -> Result<()> {
    if !client::interactive() {
        bail!("this needs confirmation; pass --yes");
    }
    eprint!("{question} [y/N] ");
    let mut a = String::new();
    std::io::stdin().read_line(&mut a)?;
    if !a.trim().eq_ignore_ascii_case("y") {
        bail!("cancelled");
    }
    Ok(())
}

fn host_cmd(cmd: HostCmd) -> Result<()> {
    match cmd {
        HostCmd::Ls { json } => {
            let all = host::list_json()?;
            if json {
                println!("{}", serde_json::to_string(&all)?);
                return Ok(());
            }
            println!("{:<16} {:<12} {:<12} ADDRESS", "NAME", "STATUS", "PROVIDER");
            for h in all {
                let s = |k: &str| h[k].as_str().unwrap_or("-").to_string();
                println!("{:<16} {:<12} {:<12} {}", s("name"), s("status"), s("provider"), s("address"));
            }
        }
        HostCmd::Add { name, target, prepared } => {
            host::add(&name, &target, prepared)?;
            println!("Ready. Use it with: boxvm --host {name} run");
        }
        HostCmd::Create { name, provider, options, yes } => {
            let p = host::Provider::load(&provider)?;
            let options = options.iter().map(|o| o.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())).with_context(|| format!("invalid option {o:?}; expected KEY=VALUE"))).collect::<Result<_>>()?;
            if !yes {
                eprintln!("{}: {}", p.title, p.note);
                ask(&format!("Create {name}?"))?;
            }
            host::create(&name, &provider, options)?;
            println!("Ready. Use it with: boxvm --host {name} run");
        }
        HostCmd::Providers { json } => {
            let all = host::Provider::all()?;
            if json {
                println!("{}", serde_json::to_string(&all.iter().map(|p| p.to_json()).collect::<Vec<_>>())?);
                return Ok(());
            }
            for p in all {
                println!("{}  {}{}\n  {}", p.name, p.title, p.missing().map(|m| format!("  ({m})")).unwrap_or_default(), p.note);
                for (k, d, h) in &p.options {
                    println!("    -o {:<26} {h}", format!("{k}={d}"));
                }
                println!();
            }
        }
        HostCmd::Start { name } => host::Host::load(&name)?.start()?,
        HostCmd::Stop { name } => host::Host::load(&name)?.stop()?,
        HostCmd::Rm { name, yes } => {
            let h = host::Host::load(&name)?;
            if h.provider.is_some() && !yes {
                ask(&format!("Delete machine {name} ({}) with all its sandboxes?", h.address))?;
            }
            h.remove()?;
        }
        HostCmd::Setup { name } => host::update(&name)?,
    }
    Ok(())
}

/// Where sandboxes run: on this machine, or somewhere else.
struct Backend(Option<Place>);

impl Backend {
    fn create(&self, name: &str, o: Create, ephemeral: bool) -> Result<()> {
        let pull = o.pull;
        let mut sb = define(name, o, None, self.0.is_some())?;
        sb.settle_idle(ephemeral)?;
        match &self.0 {
            Some(k) => k.create(&sb, ephemeral, pull)?,
            None => create_local(&mut sb, pull)?,
        }
        if let Some(Err(e)) = sb.clone.as_ref().map(|r| r.fetch(self, name)) {
            let _ = self.remove(name);
            return Err(e);
        }
        Ok(())
    }
    fn load(&self, name: &str) -> Result<Sandbox> {
        match &self.0 {
            Some(k) => k.definition(name),
            None => Sandbox::load(name),
        }
    }
    /// Change the definition; `args` are the same change as a command, for elsewhere.
    fn edit(&self, name: &str, args: &[String], change: impl FnOnce(&mut Sandbox) -> Result<()>) -> Result<()> {
        if let Some(k) = &self.0 {
            return k.edit(name, args, change);
        }
        Sandbox::load(name)?;
        let _lock = setup::lock(&config::sandbox_dir(name)?.join("edit.lock"))?;
        let mut sb = Sandbox::load(name)?;
        change(&mut sb)?;
        sb.save()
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
    fn detach(&self, name: &str, a: ExecArgs) -> Result<i32> {
        if let Some(k) = &self.0 {
            let mut args = pod_exec_args(name, a);
            args.insert(1, "--detach".into());
            return k.exec_wait(name, false, &args);
        }
        let sb = Sandbox::load(name)?;
        let spec = ExecSpec { argv: a.command, env: [sb.env, a.env].concat(), cwd: a.workdir.or(sb.workdir), user: a.user.or(sb.user), ..Default::default() };
        println!("{}", client::ask::<proto::Job>(name, &proto::Ctl::Job { spec })?.id);
        Ok(0)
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
/// `given` replaces the config file; its paths are relative to the directory.
fn define(name: &str, o: Create, given: Option<(config::FileConfig, PathBuf)>, remote: bool) -> Result<Sandbox> {
    config::valid_name(name)?;
    let cwd = std::env::current_dir()?;
    let default = cwd.join("boxvm.toml");
    let path = o.config.clone().or_else(|| (!o.no_config && default.exists()).then_some(default));
    let (mut file, base) = match (given, &path) {
        (Some(g), _) => g,
        (None, Some(p)) if p == Path::new("-") => {
            (toml::from_str(&std::io::read_to_string(std::io::stdin())?).context("in the settings")?, cwd.clone())
        }
        (None, Some(p)) => {
            let text = fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
            let f: config::FileConfig = toml::from_str(&text).with_context(|| format!("in {}", p.display()))?;
            (f, p.canonicalize()?.parent().unwrap().to_path_buf())
        }
        (None, None) => Default::default(),
    };

    // Plugins use your logins. A project must not decide that, not even by choosing a profile.
    if !file.mcp.is_empty() {
        bail!("`mcp` only works in a profile; use --mcp for this sandbox");
    }

    // A profile lies below everything else, and its paths belong to no directory.
    let mut everywhere = (vec![], vec![]);
    if let Some(p) = o.profile.as_ref().or(file.profile.as_ref()) {
        let mut p = profile::load(p)?;
        if o.profile.is_none() && !p.mcp.is_empty() {
            eprintln!("boxvm: the project chose this profile, so its MCP plugins are off; use --mcp to allow them");
            p.mcp.clear();
        }
        everywhere = (std::mem::take(&mut p.hide), std::mem::take(&mut p.protect));
        file = p.with(file);
    }

    let repo = clone::Repo::new(&o, &file)?;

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
    for m in &mut mounts {
        m.read_only |= file.read_only;
        for (list, to) in [(&everywhere.0, &mut m.hide), (&everywhere.1, &mut m.protect)] {
            for p in list {
                // Resolved like other paths, so that a symlink cannot point outside.
                if let Ok(p) = m.source.join(p).canonicalize() {
                    to.extend(p.strip_prefix(&m.source).ok().filter(|r| !r.as_os_str().is_empty()).map(PathBuf::from));
                }
            }
        }
    }
    if !mounts.is_empty() {
        guard_mounts(&mut mounts)?;
    }

    let mut mcp = file.mcp;
    mcp.extend(o.mcp);
    mcp.sort();
    mcp.dedup();
    if remote && !mcp.is_empty() {
        bail!("MCP plugins only work for sandboxes on this machine");
    }
    for p in &mcp {
        gateway::Plugin::load(p)?;
    }

    let mut network = file.network.policy();
    network.allow.extend(repo.as_ref().map(|r| r.rule.clone()));
    network.allow.extend(o.allow);
    network.deny.extend(o.deny);
    network.default = o.net.unwrap_or(network.default);
    network.allow = preset::expand(&network.allow)?;
    network.deny = preset::expand(&network.deny)?;
    network.compile()?;

    let image_name = o.image.or(file.image).unwrap_or_else(|| config::DEFAULT_IMAGE.into());
    let cpus = match o.cpus.or(file.cpus) {
        Some(n) => check_cpus(n, remote)?,
        None => host_cpus()?.min(4),
    };
    let memory_mib = check_memory(&o.memory.or(file.memory).unwrap_or("2G".into()))?;
    let disk_mib = config::parse_size_mib(&o.disk.or(file.disk).unwrap_or("20G".into()))?;
    let ports = file.ports.iter().chain(&o.ports).map(|p| config::parse_port(p)).collect::<Result<_>>()?;

    let mut env: Vec<(String, String)> = file.env.into_iter().collect();
    env.extend(parse_env(&o.env)?);
    let own_env = Some(env.iter().map(|(k, _)| k.clone()).collect());
    let workdir = o.workdir.or(repo.as_ref().map(|r| r.dir.clone())).or(file.workdir).or_else(|| mounts.first().map(|m| m.target.clone()));
    Ok(Sandbox {
        name: name.into(),
        share_uid: None,
        image: image_name,
        cpus,
        memory_mib,
        disk_mib,
        user: o.user.or(file.user),
        workdir,
        env,
        mounts,
        ports,
        idle_secs: o.idle_timeout.or(file.idle_timeout).map(|t| config::parse_idle(&t)).transpose()?,
        stop_on_alert: false,
        screen: file.screen,
        own_env,
        clone: repo,
        mcp,
        network,
    })
}

/// Neither the state nor the settings of boxvm may be seen in a sandbox.
fn guard_mounts(mounts: &mut [Mount]) -> Result<()> {
    config::guard_state(mounts, &config::data_dir()?.canonicalize()?)?;
    // Whoever changes these files decides where your logins are sent. It has to
    // exist, or the sandbox could create it.
    config::guard_state(mounts, &config::private_dir(profile::config_dir()?)?.canonicalize()?)
}

fn host_cpus() -> Result<u32> {
    Ok(std::thread::available_parallelism()?.get() as u32)
}

/// How many CPUs another machine has is for that machine to say.
fn check_cpus(n: u32, elsewhere: bool) -> Result<u32> {
    let most = host_cpus()?;
    if n == 0 {
        bail!("a sandbox needs at least 1 CPU");
    }
    if n > most && !elsewhere {
        bail!("cpus must be between 1 and {most}");
    }
    Ok(n)
}

fn check_memory(size: &str) -> Result<u64> {
    let mib = config::parse_size_mib(size)?;
    if mib < 128 {
        bail!("a sandbox needs at least 128M of memory");
    }
    Ok(mib)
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
    sb.share_uid = setup::uid_in(&image.disk, sb.user.as_deref().unwrap_or("0"));
    config::private_dir(dir.clone())?;
    let r = setup::create_disk(&image.disk, &dir.join("disk.qcow2"), sb.disk_mib)
        .and_then(|_| {
            fs::write(dir.join("base"), image.disk.to_str().context("state path is not UTF-8")?)?;
            Ok(fs::File::open(dir.join("base"))?.sync_all()?)
        })
        .and_then(|_| sb.save())
        .and_then(|_| config::sync_dir(dir.parent().context("no parent")?));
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
    let _ = fs::remove_file(config::data_dir()?.join(format!("ssh/0-{name}.boxvm.conf")));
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
            "mounts": s.mounts, "ports": s.ports, "network": s.network, "idle_timeout": config::show_idle(s.idle()), "screen": s.screen, "mcp": s.mcp, "stop_on_alert": s.stop_on_alert,
            "env": s.own_env, // only the names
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

fn bytes(n: u64) -> String {
    let (mut v, mut unit) = (n as f64, "B");
    for u in ["K", "M", "G", "T"] {
        if v < 1000.0 {
            break;
        }
        (v, unit) = (v / 1024.0, u);
    }
    if unit == "B" || v >= 100.0 { format!("{v:.0}{unit}") } else { format!("{v:.1}{unit}") }
}

fn stats(be: &Backend, names: Vec<String>, json: bool) -> Result<()> {
    let all = sandboxes(be)?;
    if let Some(n) = names.iter().find(|n| !all.iter().any(|(s, _)| s.name == **n)) {
        bail!("no sandbox named {n:?}");
    }
    let asked = !names.is_empty();
    let of: Vec<Sandbox> = all.into_iter().filter(|(s, st)| if asked { names.contains(&s.name) } else { st == "running" }).map(|(s, _)| s).collect();
    let one = |s: &Sandbox| -> Result<proto::Stats> {
        let Some(k) = &be.0 else { return client::stats(&s.name) };
        let text = k.output(&s.name, &["stats".into(), "--json".into(), s.name.clone()])?;
        let mut v: Vec<serde_json::Value> = serde_json::from_str(&text)?;
        Ok(serde_json::from_value(v.pop().context("no answer")?)?)
    };
    // At the same time: elsewhere, each one is a connection of its own.
    let got: Vec<_> = std::thread::scope(|t| of.iter().map(|s| t.spawn(|| one(s))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
    let mut rows = vec![];
    for (s, r) in of.iter().zip(got) {
        match r {
            Ok(r) => rows.push((s, r)),
            Err(e) if asked => return Err(e),
            Err(e) => eprintln!("boxvm: {e:#}"), // it may just have stopped
        }
    }
    if json {
        let v = rows.iter().map(|(s, r)| {
            let mut v = serde_json::to_value(r)?;
            v["name"] = s.name.clone().into();
            Ok(v)
        }).collect::<Result<Vec<_>>>()?;
        println!("{}", serde_json::to_string(&v)?);
        return Ok(());
    }
    println!("{:<20} {:>6} {:>5} {:>15} {:>7} {:>9} {:>7} UPTIME", "NAME", "CPU", "CPUS", "MEMORY", "DISK", "RECEIVED", "SENT");
    for (s, r) in rows {
        let memory = format!("{} of {}", bytes(r.memory_bytes), bytes(r.memory_limit_bytes));
        let m = r.uptime_seconds / 60;
        println!("{:<20} {:>5}% {:>5} {memory:>15} {:>7} {:>9} {:>7} {}h{:02}m", s.name, r.cpu_percent, r.cpus, bytes(r.disk_bytes), bytes(r.received_bytes), bytes(r.sent_bytes), m / 60, m % 60);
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

fn idle(be: &Backend, name: &str, time: Option<String>) -> Result<()> {
    let Some(t) = time else {
        println!("{}", config::show_idle(be.load(name)?.idle()));
        return Ok(());
    };
    let secs = config::parse_idle(&t)?;
    be.edit(name, &["idle".into(), name.into(), config::show_idle(secs)], |sb| {
        sb.idle_secs = Some(secs);
        Ok(())
    })
}

fn resize(be: &Backend, name: &str, cpus: Option<u32>, memory: Option<String>, disk: Option<String>, restart: bool) -> Result<()> {
    let cpus = cpus.map(|n| check_cpus(n, be.0.is_some())).transpose()?;
    let memory = memory.map(|m| check_memory(&m)).transpose()?;
    let disk = disk.map(|d| config::parse_size_mib(&d)).transpose()?;
    if disk.is_some() && be.0.as_ref().is_some_and(|p| p.is_k8s()) {
        bail!("on Kubernetes, the size of the disk is fixed");
    }
    let mut args = vec![];
    // A running pod keeps its size; the next one is made from the definition.
    if !be.0.as_ref().is_some_and(|p| p.is_k8s()) {
        args = vec!["resize".to_string(), name.into()];
        args.extend(cpus.map(|n| format!("--cpus={n}")));
        args.extend(memory.map(|m| format!("--memory={m}M")));
        args.extend(disk.map(|m| format!("--disk={m}M")));
    }
    be.edit(name, &args, |sb| {
        if let Some(d) = disk {
            if d < sb.disk_mib {
                bail!("the disk has {}M and can only grow", sb.disk_mib);
            }
            sb.disk_mib = d; // the daemon grows the file
        }
        sb.cpus = cpus.unwrap_or(sb.cpus);
        sb.memory_mib = memory.unwrap_or(sb.memory_mib);
        Ok(())
    })?;
    if be.is_running(name)? {
        if restart {
            be.stop(name)?;
            be.start(name)?;
        } else {
            eprintln!("boxvm: {name} is running and gets its new size when it starts again");
        }
    }
    Ok(())
}

fn net(be: &Backend, name: &str, cmd: Option<NetCmd>) -> Result<i32> {
    match cmd {
        Some(NetCmd::Presets) => {
            for (n, h) in preset::all()? {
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
            show_log(name, "net.log", follow, denied, json, last)?;
        }
        Some(mut cmd) => {
            if let NetCmd::Allow { rules } | NetCmd::Deny { rules } | NetCmd::Remove { rules } = &mut cmd {
                *rules = preset::expand(rules)?;
            }
            let (verb, rules) = match &cmd {
                NetCmd::Allow { rules } => ("allow", rules.clone()),
                NetCmd::Deny { rules } => ("deny", rules.clone()),
                NetCmd::Remove { rules } => ("remove", rules.clone()),
                NetCmd::Default { action } => ("default", vec![if *action == Action::Allow { "allow" } else { "deny" }.into()]),
                _ => unreachable!(),
            };
            let args = [vec!["net".into(), name.into(), verb.into(), "--".into()], rules].concat();
            be.edit(name, &args, |sb| edit_policy(&mut sb.network, &cmd))?;
        }
    }
    Ok(0)
}

fn mcps(be: &Backend, name: Option<String>, tools: Option<String>, json: bool, cmd: Option<McpsCmd>) -> Result<()> {
    if let Some(p) = tools {
        return gateway::list_tools(&p);
    }
    let Some(name) = name else {
        if cmd.is_some() {
            bail!("which sandbox? Use: boxvm mcps SANDBOX allow|remove|log");
        }
        return gateway::list(json);
    };
    if be.0.is_some() {
        bail!("MCP plugins only work for sandboxes on this machine");
    }
    match cmd {
        None => be.load(&name)?.mcp.iter().for_each(|p| println!("{p}")),
        Some(McpsCmd::Log { follow, denied, json, last }) => {
            be.load(&name)?;
            show_log(&name, "mcp.log", follow, denied, json, last)?;
        }
        Some(McpsCmd::Allow { plugins }) => {
            for p in &plugins {
                gateway::Plugin::load(p)?;
            }
            let own = config::private_dir(profile::config_dir()?)?.canonicalize()?;
            be.edit(&name, &[], |sb| {
                // Made by an older version, which did not hide it.
                if sb.mounts.iter().any(|m| own.strip_prefix(&m.source).is_ok_and(|r| !m.hide.iter().any(|h| r.starts_with(h)))) {
                    bail!("sandbox {} can see {}, so it could change the plugins; create a new one", sb.name, own.display());
                }
                sb.mcp.extend(plugins);
                sb.mcp.sort();
                sb.mcp.dedup();
                Ok(())
            })?;
        }
        Some(McpsCmd::Remove { plugins }) => be.edit(&name, &[], |sb| {
            if let Some(p) = plugins.iter().find(|p| !sb.mcp.contains(p)) {
                bail!("the sandbox does not use {p:?}");
            }
            sb.mcp.retain(|p| !plugins.contains(p));
            Ok(())
        })?,
    }
    Ok(())
}

fn show_log(name: &str, file: &str, follow: bool, denied: bool, json: bool, last: Option<usize>) -> Result<()> {
    let path = config::sandbox_dir(name)?.join(file);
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
        let what = match v.get("plugin") {
            Some(_) => format!("{} {}", s("plugin").escape_debug(), s("tool").escape_debug()),
            None => format!("{}:{}", s("host").escape_debug(), v["port"]),
        };
        println!("{}", format!("{} {:<5} {what}  {detail}", s("time"), s("verdict")).trim_end());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kubectl_plugin_uses_the_cluster() {
        let on = |args: &[&str]| parse(args.iter().map(Into::into).collect()).cluster.cluster().is_some();
        assert!(on(&["/usr/local/bin/kubectl-boxvm", "-n", "team", "ls"]));
        assert!(on(&["boxvm", "--k8s", "ls"]));
        assert!(!on(&["/usr/local/bin/boxvm", "ls"]));
    }
}
