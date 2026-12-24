//! `boxvm code`: open a sandbox in VS Code or VSCodium, like a dev container.
//!
//! The editors connect over SSH. There is no listening port: ssh's ProxyCommand
//! runs `boxvm __ssh NAME`, which starts `sshd -i` in the guest for that one
//! connection. So whoever can connect could already use `boxvm exec`.

use crate::config::{data_dir, private_dir, FileConfig, Mount, Sandbox};
use crate::ops::Ops;
use crate::policy::Action;
use crate::{define, defer_signals, net, setup, Backend, Create, ExecArgs, NetCmd};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(clap::ValueEnum, Clone, Copy, PartialEq, Debug)]
pub enum Editor {
    Code,
    Codium,
    /// IntelliJ IDEA, on the shared files; only the terminal is in the sandbox
    Idea,
    /// OpenIDE, in the same way
    Openide,
    /// Only set up SSH
    None,
}

impl Editor {
    fn program(self) -> &'static str {
        match self {
            Editor::Codium => "codium",
            Editor::Idea => "idea",
            Editor::Openide => "openide",
            _ => "code",
        }
    }
    /// Works on this machine's files instead of connecting to the sandbox.
    fn is_local(self) -> bool {
        matches!(self, Editor::Idea | Editor::Openide)
    }
    fn extension(self) -> &'static str {
        if self == Editor::Codium { "jeanp413.open-remote-ssh" } else { "ms-vscode-remote.remote-ssh" }
    }
}

// ---- devcontainer.json ----

#[derive(Default, Debug)]
struct Dev {
    config: FileConfig,
    folder: String,
    commands: Vec<Vec<String>>,
    extensions: Vec<String>,
    ignored: Vec<String>,
}

/// JSON with comments and trailing commas, as editors write it.
fn strip_jsonc(s: &str) -> String {
    let (mut out, mut it, mut in_str) = (String::new(), s.chars().peekable(), false);
    while let Some(c) = it.next() {
        if in_str {
            out.push(c);
            match c {
                '\\' => out.extend(it.next()),
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match (c, it.peek()) {
            ('/', Some('/')) => while it.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                it.next();
                let mut last = ' ';
                for c in it.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (']' | '}', _) => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.truncate(end - 1);
                }
                out.push(c);
            }
            _ => {
                in_str = c == '"';
                out.push(c);
            }
        }
    }
    out
}

/// The part of devcontainer.json that makes sense for a VM. The file comes with
/// the project, so it gets no access to this machine: nothing of it runs here,
/// and it cannot read local environment variables.
fn devcontainer(text: &str, base: &str) -> Result<Dev> {
    let v: Value = serde_json::from_str(&strip_jsonc(text))?;
    let o = v.as_object().context("expected an object")?;
    for k in ["build", "dockerFile", "dockerComposeFile"] {
        ensure!(!o.contains_key(k), "`{k}` is not supported; build the image yourself and pass it with --image");
    }
    let mut d = Dev { folder: format!("/workspaces/{base}"), ..Default::default() };
    let fill = |s: &str, folder: &str| -> Option<String> {
        let s = s.replace("${localWorkspaceFolderBasename}", base).replace("${containerWorkspaceFolderBasename}", folder.rsplit('/').next().unwrap_or(""))
            .replace("${containerWorkspaceFolder}", folder);
        (!s.contains("${")).then_some(s)
    };
    if let Some(f) = o.get("workspaceFolder").and_then(Value::as_str) {
        d.folder = fill(f, "").with_context(|| format!("unsupported variable in workspaceFolder {f:?}"))?;
    }
    let folder = d.folder.clone();
    let c = &mut d.config;
    c.workdir = Some(folder.clone());
    for (k, v) in o {
        let mut ok = true;
        match k.as_str() {
            "image" => c.image = Some(v.as_str().context("image must be a string")?.into()),
            "containerUser" if o.contains_key("remoteUser") => {}
            "remoteUser" | "containerUser" => c.user = v.as_str().map(Into::into),
            "containerEnv" | "remoteEnv" => {
                for (n, x) in v.as_object().into_iter().flatten() {
                    match x.as_str().and_then(|x| fill(x, &folder)) {
                        Some(x) => { c.env.insert(n.clone(), x); }
                        None => d.ignored.push(format!("{k}.{n}")),
                    }
                }
            }
            "forwardPorts" => for p in v.as_array().into_iter().flatten() {
                match p.as_u64() {
                    Some(p) => c.ports.push(p.to_string()),
                    None => d.ignored.push(format!("forwardPorts {p}")),
                }
            },
            "onCreateCommand" | "updateContentCommand" | "postCreateCommand" => {} // in order, below
            "customizations" => {
                let list = |p: &str| v.pointer(p).and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>();
                d.extensions = list("/vscode/extensions").into_iter().filter(|e| !e.starts_with('-')).collect();
                c.network.allow = list("/boxvm/allow");
            }
            "workspaceFolder" | "name" | "$schema" | "overrideCommand" | "shutdownAction" | "portsAttributes" | "otherPortsAttributes" | "waitFor" => {}
            _ => ok = false,
        }
        if !ok {
            d.ignored.push(k.clone());
        }
    }
    ensure!(c.image.is_some(), "it names no `image`");
    for k in ["onCreateCommand", "updateContentCommand", "postCreateCommand"] {
        let mut add = |v: &Value| match v {
            Value::String(s) if !s.is_empty() => d.commands.push(vec!["sh".into(), "-c".into(), s.clone()]),
            Value::Array(a) if !a.is_empty() => d.commands.push(a.iter().filter_map(|x| x.as_str().map(Into::into)).collect()),
            _ => {}
        };
        match o.get(k) {
            Some(Value::Object(m)) => m.values().for_each(&mut add),
            Some(v) => add(v),
            None => {}
        }
    }
    Ok(d)
}

// ---- The command ----

pub fn note(s: impl std::fmt::Display) {
    // Parts of messages come from project files and the guest.
    eprintln!("boxvm: {}", s.to_string().chars().filter(|c| !c.is_control()).collect::<String>());
}

/// A sandbox name for a directory.
pub fn name_for(dir: &str) -> String {
    let s: String = dir.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
    s.trim_matches('-').to_string()
}

pub fn main(be: &Backend, name: Option<String>, editor: Option<Editor>, opts: Create) -> Result<i32> {
    let cwd = std::env::current_dir()?.canonicalize()?;
    let base = cwd.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    let derived = name.is_none();
    let name = name.unwrap_or_else(|| name_for(&base));
    ensure!(!name.is_empty(), "give the sandbox a name: boxvm code NAME");
    crate::config::valid_name(&name)?;
    let editor = find_editor(editor)?;
    ensure!(!editor.is_local() || be.0.is_none(), "{} edits files on this machine, which a remote sandbox does not share; use --editor code, codium or none", editor.program());

    let mut dev = Dev::default();
    if !open_existing(be, &name, &cwd, derived, &opts, "boxvm code")? {
        dev = defer_signals(|| create(be, &name, &cwd, &base, opts))?;
    }
    be.start(&name)?;
    let sb = be.load(&name)?;
    let (user, home) = prepare(be, &sb)?;
    for c in dev.commands {
        note(format!("running {}", c.join(" ")));
        let code = be.exec(&name, false, ExecArgs { command: c, ..Default::default() })?;
        if code != 0 {
            note(format!("the command failed with code {code}; if it needs the network, see `boxvm{} net {name} log --denied`", be.0.as_ref().map(|p| p.flag()).unwrap_or_default()));
        }
    }
    let host = ssh_config(be, &name, &user)?;
    if editor.is_local() {
        let shared = sb.mounts.iter().find(|m| cwd.starts_with(&m.source)).or(sb.mounts.first()).context("the sandbox shares no directory with this machine")?;
        let project = if cwd.starts_with(&shared.source) { &cwd } else { &shared.source };
        // The launcher stays in the foreground until the IDE quits.
        Command::new(editor.program()).arg(project).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()
            .with_context(|| format!("starting {}", editor.program()))?;
        println!("To get a sandbox terminal in the IDE, set Settings > Tools > Terminal > Shell path to:\n  boxvm shell {name}");
        return Ok(0);
    }
    let folder = sb.workdir.filter(|w| w != "/").unwrap_or(home);
    open(editor, &user, &host, &folder)?;
    if !dev.extensions.is_empty() && editor != Editor::None {
        install_extensions(be, &name, editor, &user, &dev.extensions)?;
    }
    Ok(0)
}

/// Whether the sandbox exists; fails if it is not the one that was meant.
pub fn open_existing(be: &Backend, name: &str, cwd: &Path, derived: bool, opts: &Create, command: &str) -> Result<bool> {
    let exists = match &be.0 {
        Some(k) => k.list()?.iter().any(|(s, _)| s.name == name),
        None => Sandbox::load(name).is_ok(),
    };
    if exists {
        ensure!(*opts == Create::default(), "sandbox {name} already exists; options such as --image only apply to a new one");
        if derived && be.0.is_none() {
            ensure!(be.load(name)?.mounts.iter().any(|m| m.source == cwd),
                "sandbox {name} exists but does not share this directory; open it with `{command} {name}` or choose another name");
        }
        note(format!("opening existing sandbox {name}"));
    }
    Ok(exists)
}

/// Share the project directory, by default at the same path.
pub fn share(cwd: &Path, target: Option<&str>, f: &mut FileConfig) -> Result<()> {
    ensure!(cwd.parent().is_some() && std::env::var_os("HOME").is_none_or(|h| Path::new(&h) != cwd),
        "this would share your whole home directory; run it in a project directory");
    // `:` separates the parts of a mount.
    ensure!(!cwd.to_str().context("the directory name is not UTF-8")?.contains(':') && !target.is_some_and(|t| t.contains(':')), "the directory name contains ':'");
    f.mounts.push(target.map_or(".".into(), |t| format!(".:{t}")));
    // Files that tools on this machine run or trust.
    f.protect.extend([".git/hooks", ".git/config", ".devcontainer", ".devcontainer.json"].iter().filter(|p| cwd.join(p).exists()).map(|p| p.to_string()));
    Ok(())
}

fn create(be: &Backend, name: &str, cwd: &Path, base: &str, mut opts: Create) -> Result<Dev> {
    let mut dev = Dev::default();
    let mut file = None;
    let own_config = opts.config.is_some() || (!opts.no_config && cwd.join("boxvm.toml").exists());
    if !own_config {
        dev.folder = format!("/workspaces/{base}");
        let found = [".devcontainer/devcontainer.json", ".devcontainer.json"].iter().find(|p| !opts.no_config && cwd.join(p).exists());
        if let Some(p) = found {
            dev = devcontainer(&fs::read_to_string(cwd.join(p))?, base).with_context(|| format!("in {p}"))?;
            note(format!("using {p}"));
            if !dev.ignored.is_empty() {
                note(format!("not supported, ignored: {}", dev.ignored.join(", ")));
            }
        }
        let mut f = std::mem::take(&mut dev.config);
        if opts.mounts.is_empty() {
            share(cwd, Some(&dev.folder), &mut f)?;
        }
        file = Some((f, cwd.to_path_buf()));
        opts.no_config = true;
    }
    launch(be, name, opts, file)?;
    Ok(dev)
}

/// Create the sandbox; one that is elsewhere gets copies of the shared directories.
pub fn launch(be: &Backend, name: &str, opts: Create, file: Option<(FileConfig, PathBuf)>) -> Result<()> {
    let elsewhere = "this works on your current directory; to start with a repository, use `boxvm create NAME --clone`";
    ensure!(opts.clone.is_none(), elsewhere);
    let pull = opts.pull;
    let mut sb = define(name, opts, file, be.0.is_some())?;
    ensure!(sb.clone.is_none(), elsewhere);
    sb.settle_idle(false)?;
    let Some(k) = &be.0 else {
        note(format!("creating {name} from {}", sb.image));
        return crate::create_local(&mut sb, pull);
    };
    // Other places cannot see this machine's directories, so it gets copies.
    let mounts = std::mem::take(&mut sb.mounts);
    note(format!("creating {name} from {} with{}", sb.image, k.flag()));
    k.create(&sb, false, pull)?;
    let copy = || -> Result<()> {
        be.start(name)?;
        mounts.iter().try_for_each(|m| copy_in(be, &sb, m))
    };
    if let Err(e) = copy() {
        let _ = be.remove(name);
        return Err(e);
    }
    if !mounts.is_empty() {
        note("this sandbox works on a copy: push or copy back your changes before you delete it");
    }
    Ok(())
}

/// Copy a directory into the sandbox, without hidden paths and what git ignores.
fn copy_in(be: &Backend, sb: &Sandbox, m: &Mount) -> Result<()> {
    let mut tar = Command::new("tar");
    tar.arg("-c").arg("-C").arg(&m.source).args(["--anchored", "--no-wildcards"]);
    for h in &m.hide {
        tar.arg(format!("--exclude=./{}", h.to_str().context("path is not UTF-8")?));
    }
    let mut list: Vec<u8> = b"./".to_vec();
    if m.source.join(".git").exists() {
        let o = Command::new("git").arg("-C").arg(&m.source).args(["ls-files", "-z", "-co", "--exclude-standard"]).output().context("running git")?;
        ensure!(o.status.success(), "git ls-files failed: {}", String::from_utf8_lossy(&o.stderr).trim());
        list = b"./.git".to_vec();
        for f in o.stdout.split(|b| *b == 0).filter(|f| !f.is_empty()) {
            let p = m.source.join(std::os::unix::ffi::OsStrExt::from_bytes(f) as &std::ffi::OsStr);
            if p.symlink_metadata().is_ok() {
                list.extend(b"\0./");
                list.extend(f);
            }
        }
        note(format!("copying {} to {}, without files that git ignores", m.source.display(), m.target));
    } else {
        note(format!("copying {} to {}", m.source.display(), m.target));
    }
    let mut a = tar.args(["--null", "-T", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().context("running tar")?;
    let mut input = a.stdin.take().unwrap();
    let feed = std::thread::spawn(move || input.write_all(&list));
    let script = r#"mkdir -p "$1" && tar -x -o -C "$1" && chown -R "$2" "$1""#;
    let b = in_guest(be, &sb.name, script, &[&m.target, sb.user.as_deref().unwrap_or("0")])?.stdin(a.stdout.take().unwrap()).status()?;
    let _ = feed.join();
    ensure!(a.wait()?.success() && b.success(), "copying {} failed", m.source.display());
    Ok(())
}

fn in_guest(be: &Backend, name: &str, script: &str, args: &[&str]) -> Result<Command> {
    let mut a: Vec<String> = ["exec", name, "--user=0", "--workdir=/", "--", "sh", "-c", script, "sh"].map(String::from).to_vec();
    a.extend(args.iter().map(|s| s.to_string()));
    Ops { cluster: be.0.clone() }.command(&a)
}

// ---- SSH in the guest ----

const PROBE: &str = r#"
PATH=$PATH:/usr/sbin:/sbin
command -v "$1" >/dev/null && echo yes || echo no
. /etc/os-release 2>/dev/null; echo "$ID""#;

/// Arguments: the packages for apt, apk and dnf.
const INSTALL: &str = r#"
exec >&2
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq && apt-get install -qqy --no-install-recommends $1 >/tmp/boxvm-install.log 2>&1 || { tail -5 /tmp/boxvm-install.log; exit 1; }
elif command -v apk >/dev/null; then
  apk add -q $2
elif command -v dnf >/dev/null; then
  dnf install -qy $3
else
  echo "no known package manager"; exit 1
fi"#;

const CONFIGURE: &str = r#"
set -e
PATH0=$PATH; PATH=$PATH:/usr/sbin:/sbin
name=
while IFS=: read -r n _ u g _ h _; do
  if [ "$n" = "$1" ] || [ "$u" = "$1" ]; then name=$n uid=$u gid=$g home=$h; break; fi
done < /etc/passwd
[ -n "$name" ] || { echo "user $1 has no entry in /etc/passwd, which SSH needs" >&2; exit 1; }
mkdir -p /etc/boxvm && cd /etc/boxvm
printf '%s\n' "$2" > authorized_keys
(umask 077; printf '%s\n' "$3" > host_key)
cat > sshd_config <<EOF
HostKey /etc/boxvm/host_key
AuthorizedKeysFile /etc/boxvm/authorized_keys
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitRootLogin prohibit-password
Subsystem sftp internal-sftp
EOF
# "!" means locked, which also stops keys. "*" only means there is no password.
sed -i "s/^$name:!!*/$name:*/" /etc/shadow 2>/dev/null || true
[ -d "$home" ] || { mkdir -p "$home"; chown "$uid:$gid" "$home"; }
# Login shells reset PATH and would lose what the image added to it.
mkdir -p /etc/profile.d; printf "export PATH='%s'\n" "$PATH0" > /etc/profile.d/boxvm.sh
printf '%s\n%s\n' "$name" "$home""#;

/// Run a script as root and return the lines it prints.
fn lines(be: &Backend, name: &str, script: &str, args: &[&str]) -> Result<Vec<String>> {
    let o = in_guest(be, name, script, args)?.stdin(Stdio::null()).stderr(Stdio::inherit()).output()?;
    ensure!(o.status.success(), "a setup step in {name} failed");
    Ok(String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect())
}

/// Install a program unless it is there, allowing the package mirror meanwhile.
/// `packages` are those for apt, apk and dnf.
fn need(be: &Backend, sb: &Sandbox, program: &str, what: &str, packages: [&str; 3]) -> Result<()> {
    let probe = lines(be, &sb.name, PROBE, &[program])?;
    if probe.first().map(String::as_str) != Some("yes") {
        let os = probe.get(1).map_or("", String::as_str);
        let rule = match os {
            "debian" => Some("@debian"),
            "ubuntu" => Some("@ubuntu"),
            "alpine" => Some("@alpine"),
            _ => None,
        }.filter(|r| sb.network.default == Action::Deny && !sb.network.allow.iter().any(|a| a == r));
        note(format!("installing {what} in {}{}", sb.name, rule.map(|r| format!("; allowing {r} until that is done")).unwrap_or_default()));
        defer_signals(|| {
            let rules = |r: &str| vec![r.to_string()];
            if let Some(r) = rule {
                net(be, &sb.name, Some(NetCmd::Allow { rules: rules(r) }))?;
            }
            let done = lines(be, &sb.name, INSTALL, &packages);
            if let Some(r) = rule {
                net(be, &sb.name, Some(NetCmd::Remove { rules: rules(r) }))?;
            }
            done.with_context(|| format!("could not install {what}; allow the package mirror with `boxvm net`, or use an image that has it"))
        })?;
    }
    Ok(())
}

/// The command that opens the tmux session of a sandbox, or comes back to it.
pub fn tmux(be: &Backend, name: &str) -> Result<Vec<String>> {
    need(be, &be.load(name)?, "tmux", "tmux", ["tmux", "tmux", "tmux"])?;
    // The same shell as without tmux. Someone's own settings win.
    let script = r#"
        for s in /bin/bash "$SHELL" /bin/sh; do [ -x "$s" ] && break; done; export SHELL="$s"
        [ -e "$HOME/.tmux.conf" ] || [ -e "$HOME/.config/tmux/tmux.conf" ] ||
          set -- start-server ';' set -g mouse on ';'
        exec tmux -u "$@" new-session -A -s boxvm"#;
    Ok(["sh", "-c", script, "sh"].map(String::from).to_vec())
}

/// Make sure the sandbox has an SSH server that accepts our key.
fn prepare(be: &Backend, sb: &Sandbox) -> Result<(String, String)> {
    need(be, sb, "sshd", "an SSH server", ["openssh-server ca-certificates curl git", "openssh-server bash ca-certificates curl git libstdc++ tar", "openssh-server git tar"])?;
    let user = sb.user.as_deref().and_then(|u| u.split(':').next()).filter(|u| !u.is_empty()).unwrap_or("0");
    let key = fs::read_to_string(key_file("id_ed25519")?.with_extension("pub"))?;
    let host_key = fs::read_to_string(key_file("host_ed25519")?)?;
    let r = lines(be, &sb.name, CONFIGURE, &[user, key.trim(), host_key.trim()])?;
    let [user, home] = <[String; 2]>::try_from(r).ok().context("unexpected reply from the sandbox")?;
    // This ends up in command lines here, and the guest is not trusted.
    ensure!(!user.starts_with('-') && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)), "unusable user name {user:?}");
    Ok((user, home))
}

/// ProxyCommand: one SSH connection on stdin and stdout. In a cluster this runs
/// next to the sandbox, where the image's environment is known.
pub fn proxy(be: &Backend, host: &str) -> Result<i32> {
    let name = host.split('.').next().unwrap_or_default();
    be.start(name)?;
    if let Some(k) = &be.0 {
        return k.exec(name, false, &["__ssh".into(), name.into()]);
    }
    let env = set_env(&Sandbox::load(name)?.env);
    let script = r#"
        [ -s /etc/boxvm/sshd_config ] || { echo "boxvm: set this sandbox up first: boxvm code NAME" >&2; exit 1; }
        mkdir -p -m 755 /run/sshd; PATH=$PATH:/usr/sbin:/sbin
        exec "$(command -v sshd)" -i -f /etc/boxvm/sshd_config ${1:+-o "$1"}"#;
    let command = ["sh", "-c", script, "sh", &env].map(String::from).to_vec();
    be.exec(name, false, ExecArgs { command, user: Some("0".into()), workdir: Some("/".into()), env: vec![] })
}

/// sshd starts sessions with an empty environment, so hand it the sandbox's.
fn set_env(env: &[(String, String)]) -> String {
    let mut last = std::collections::BTreeMap::new();
    for (k, v) in env {
        let skip = ["HOME", "USER", "LOGNAME", "SHELL", "PWD", "TERM"].contains(&k.as_str()) || k.contains(['"', '\\']) || k.chars().chain(v.chars()).any(char::is_control);
        if !skip {
            last.insert(k, v);
        }
    }
    let v: Vec<String> = last.iter().map(|(k, v)| format!("\"{k}={}\"", v.replace('\\', "\\\\").replace('"', "\\\""))).collect();
    if v.is_empty() { String::new() } else { format!("SetEnv={}", v.join(" ")) }
}

// ---- SSH on this machine ----

fn ssh_dir() -> Result<PathBuf> {
    private_dir(data_dir()?.join("ssh"))
}

fn key_file(name: &str) -> Result<PathBuf> {
    let p = ssh_dir()?.join(name);
    let _lock = setup::lock(&ssh_dir()?.join("lock"))?;
    if !p.with_extension("pub").exists() {
        let _ = fs::remove_file(&p);
        setup::run(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "boxvm", "-f"]).arg(&p))?;
    }
    Ok(p)
}

fn quote(s: &str) -> String {
    let plain = !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-=:@+,".contains(&b));
    if plain { s.into() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// All sandboxes have the same host key, so that editors that insist on checking
/// it need not ask. It proves nothing, and does not have to: the ProxyCommand
/// decides which sandbox answers.
fn known_hosts(suffix: &str) -> Result<String> {
    Ok(format!("*.{suffix} {}", fs::read_to_string(key_file("host_ed25519")?.with_extension("pub"))?))
}

fn host_block(suffix: &str, proxy: &str, key: &str, known: &str) -> String {
    format!("# Written by boxvm\n\
Host *.{suffix}\n  ProxyCommand {proxy} __ssh %n\n  IdentityFile \"{key}\"\n  IdentitiesOnly yes\n  IdentityAgent none\n  \
ForwardAgent no\n  ForwardX11 no\n  ServerAliveInterval 30\n  \
StrictHostKeyChecking yes\n  UserKnownHostsFile \"{known}\"\n  LogLevel ERROR\n")
}

fn write_private(p: &Path, text: &[u8]) -> Result<()> {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.write_all(text)?;
    fs::rename(&tmp, p).with_context(|| format!("writing {}", p.display()))
}

/// Put an Include at the top of an ssh config, where it is not inside a Host
/// block and wins over later settings such as `ForwardAgent yes`.
fn include(config: &Path, line: &str) -> Result<()> {
    let path = config.canonicalize().unwrap_or(config.to_path_buf()); // it may be a symlink
    let old = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if old.split(|b| *b == b'\n').any(|l| l.trim_ascii() == line.as_bytes()) {
        return Ok(());
    }
    let mode = fs::metadata(&path).map(|m| m.permissions());
    write_private(&path, &[b"# Added by `boxvm code`\n", line.as_bytes(), b"\n\n", &old].concat())?;
    if let Ok(m) = mode {
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(m.mode() & 0o777));
    }
    note(format!("added one Include line to {}", config.display()));
    Ok(())
}

/// What boxvm reads. Editors started from the desktop, or a tmux server, may not have these.
pub const ENVIRONMENT: [&str; 4] = ["XDG_RUNTIME_DIR", "XDG_DATA_HOME", "KUBECONFIG", "BOXVM_KERNEL_DIR"];

/// Let ssh find sandboxes as NAME.SUFFIX, and return that name for this one.
fn ssh_config(be: &Backend, name: &str, user: &str) -> Result<String> {
    let exe = std::env::current_exe()?.to_str().context("path is not UTF-8")?.to_string();
    let mut cmd: Vec<String> = vec!["env".into()];
    cmd.extend(ENVIRONMENT.iter().filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}"))));
    cmd.push(format!("BOXVM_K8S={}", be.0.as_ref().is_some_and(|p| p.is_k8s())));
    cmd.push("BOXVM_HOST=".into());
    cmd.push(exe);
    let (suffix, file) = match &be.0 {
        None => {
            ("boxvm".to_string(), "local.conf".to_string())
        }
        Some(k) => {
            let (args, suffix) = k.pinned()?;
            cmd.extend(args);
            // Sorts before local.conf, whose pattern matches these hosts too.
            (suffix.clone(), format!("k-{suffix}.conf"))
        }
    };
    let proxy = cmd.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ").replace('%', "%%");
    let (dir, key) = (ssh_dir()?, key_file("id_ed25519")?);
    let known = dir.join(&file).with_extension("known_hosts");
    write_private(&known, known_hosts(&suffix)?.as_bytes())?;
    let text = |p: &Path| p.to_str().map(String::from).context("path is not UTF-8");
    write_private(&dir.join(&file), host_block(&suffix, &proxy, &text(&key)?, &text(&known)?).as_bytes())?;
    // Some editors let the config override the user they were told, so it has to
    // be right there too, and only there: they differ in which entry wins.
    let host = format!("{name}.{suffix}");
    let (own, own_text) = (format!("0-{host}.conf"), format!("Host {host}\n  User {user}\n"));
    write_private(&dir.join(&own), own_text.as_bytes())?;
    for f in fs::read_dir(&dir)?.flatten() {
        let gone = f.file_name().to_str().and_then(|f| f.strip_prefix("0-")?.strip_suffix(".boxvm.conf").map(String::from))
            .is_some_and(|n| !n.contains('.') && Sandbox::load(&n).is_err());
        if gone {
            let _ = fs::remove_file(f.path());
        }
    }
    let home = private_dir(PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".ssh"))?;
    include(&home.join("config"), &format!("Include \"{}/*.conf\"", dir.display()))?;
    if wsl().is_some() {
        windows_config(&suffix, &file, &cmd, &key, (&own, &own_text))?;
    }
    Ok(host)
}

// ---- WSL: the editor runs on Windows and reaches us through wsl.exe ----

fn wsl() -> Option<String> {
    std::env::var("WSL_DISTRO_NAME").ok().filter(|d| !d.is_empty())
}

fn wslpath(flag: &str, p: &str) -> Result<String> {
    Ok(setup::run(Command::new("wslpath").args([flag, p]))?.trim().to_string())
}

fn cmd_exe() -> Command {
    let mut c = Command::new("cmd.exe");
    c.current_dir("/mnt/c"); // it cannot start in a Linux directory
    c
}

fn windows_config(suffix: &str, file: &str, cmd: &[String], key: &Path, own: (&str, &str)) -> Result<()> {
    let profile = setup::run(cmd_exe().args(["/c", "echo %UserProfile%"])).context("asking Windows for your profile directory")?;
    let ssh = PathBuf::from(wslpath("-u", profile.trim())?).join(".ssh");
    fs::create_dir_all(ssh.join("boxvm"))?;
    let system = setup::run(cmd_exe().args(["/c", "echo %SystemRoot%"]))?;
    ensure!(cmd.iter().all(|a| !a.contains(['"', ' ', '%', '&', '|', '<', '>', '^'])), "paths with spaces or special characters do not work from Windows");
    let proxy = format!("{}\\System32\\wsl.exe -d {} -e {}", system.trim(), wsl().unwrap_or_default(), cmd.join(" "));
    write_private(&ssh.join("boxvm/id_ed25519"), &fs::read(key)?)?;
    write_private(&ssh.join("boxvm").join(file), host_block(suffix, &proxy, "~/.ssh/boxvm/id_ed25519", "~/.ssh/boxvm/known_hosts").as_bytes())?;
    write_private(&ssh.join("boxvm/known_hosts"), known_hosts("boxvm")?.as_bytes())?;
    write_private(&ssh.join("boxvm").join(own.0), own.1.as_bytes())?;
    include(&ssh.join("config"), "Include boxvm/*.conf")
}

// ---- Editors ----

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// Fails before anything is created if the editor cannot connect.
fn find_editor(wanted: Option<Editor>) -> Result<Editor> {
    let e = match wanted {
        Some(Editor::None) => return Ok(Editor::None),
        Some(e) => e,
        None => match [Editor::Code, Editor::Codium].into_iter().find(|e| on_path(e.program())) {
            Some(e) => e,
            None => {
                note("found neither `code` nor `codium`; only setting up SSH");
                return Ok(Editor::None);
            }
        },
    };
    if e.is_local() {
        ensure!(on_path(e.program()), "`{}` is not in your PATH; in the IDE, use Tools > Create Command-line Launcher", e.program());
        return Ok(e);
    }
    let list = run_editor(e, &["--list-extensions"])?.stdin(Stdio::null()).stderr(Stdio::null()).output().with_context(|| format!("running {}", e.program()))?;
    let list = String::from_utf8_lossy(&list.stdout).to_lowercase();
    ensure!(list.lines().any(|l| l.trim() == e.extension()), "{0} needs an extension to connect; install it with: {0} --install-extension {1}", e.program(), e.extension());
    Ok(e)
}

fn run_editor(e: Editor, args: &[&str]) -> Result<Command> {
    let mut c;
    if wsl().is_some() {
        // cmd.exe has its own idea of quoting, so only pass what needs none.
        for a in args {
            ensure!(a.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-+@".contains(&b)), "{a:?} cannot be passed to Windows; use a path without spaces or special characters");
        }
        c = cmd_exe();
        c.args(["/c", e.program()]);
    } else {
        c = Command::new(e.program());
    }
    c.args(args);
    Ok(c)
}

fn open(e: Editor, user: &str, host: &str, folder: &str) -> Result<()> {
    println!("ssh {user}@{host}");
    if e == Editor::None {
        println!("folder: {}", folder.escape_debug());
        return Ok(());
    }
    ensure!(folder.starts_with('/'), "invalid folder {folder:?}");
    let st = run_editor(e, &["--remote", &format!("ssh-remote+{user}@{host}"), folder])?.stdin(Stdio::null()).status()?;
    if !st.success() {
        bail!("{} could not be started", e.program());
    }
    Ok(())
}

/// The editor puts its server into the sandbox when it first connects. After
/// that, the server's own command line can install extensions.
fn install_extensions(be: &Backend, name: &str, e: Editor, user: &str, ids: &[String]) -> Result<()> {
    let ids: Vec<&str> = ids.iter().map(String::as_str)
        .filter(|i| !i.starts_with('-') && i.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))).collect();
    note(format!("waiting for the editor to connect, then installing {}", ids.join(", ")));
    let script = r#"
        kind=$1; shift; i=0
        while [ $i -lt 120 ]; do
          for s in "$HOME"/.$kind/cli/servers/*/server/bin/code-server "$HOME"/.$kind/bin/*/bin/code*-server "$HOME"/.$kind/bin/*/bin/codium-server; do
            case $s in *.staging/*) continue;; esac; [ -x "$s" ] && [ -x "${s%/bin/*}/node" ] && break 2
          done
          s=; i=$((i+1)); sleep 1
        done
        [ -n "$s" ] || { echo "the editor did not connect in time" >&2; exit 1; }
        sleep 1; r=0
        for x; do "$s" --install-extension "$x" >/tmp/boxvm-ext.log 2>&1 && echo "installed $x" || { echo "could not install $x: $(grep -im1 -E 'error|fail|not found' /tmp/boxvm-ext.log)"; r=1; }; done
        exit $r"#;
    let kind = if e == Editor::Codium { "vscodium-server" } else { "vscode-server" };
    let mut command: Vec<String> = ["sh", "-c", script, "sh", kind].map(String::from).to_vec();
    command.extend(ids.iter().map(|s| s.to_string()));
    let r = be.exec(name, false, ExecArgs { command, user: Some(user.into()), workdir: Some("/".into()), env: vec![] })?;
    if r != 0 {
        note(format!("some extensions are missing. They need `boxvm{} net {name} allow {}`", be.0.as_ref().map(|p| p.flag()).unwrap_or_default(), if e == Editor::Codium { "@open-vsx" } else { "@vscode" }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_devcontainer() {
        let d = devcontainer(r#"{
            // comment with "quotes"
            "image": "x/y:1", /* a, } */
            "remoteUser": "node", "containerUser": "root",
            "containerEnv": {"A": "http://x//y,]", "B": "${localEnv:SECRET}", "C": "${containerWorkspaceFolder}/z"},
            "forwardPorts": [3000, "db:5432"],
            "postCreateCommand": {"a": "npm ci", "b": ["echo", "x y"]},
            "onCreateCommand": "first",
            "customizations": {"vscode": {"extensions": ["a.b", "-c.d"]}, "boxvm": {"allow": ["@npm"]}},
            "initializeCommand": "evil", "features": {},
        }"#, "app").unwrap();
        assert_eq!(d.config.image.as_deref(), Some("x/y:1"));
        assert_eq!(d.config.user.as_deref(), Some("node"));
        assert_eq!(d.config.env["A"], "http://x//y,]");
        assert_eq!(d.config.env["C"], "/workspaces/app/z");
        assert_eq!(d.config.ports, ["3000"]);
        assert_eq!(d.config.network.allow, ["@npm"]);
        assert_eq!(d.commands, [vec!["sh", "-c", "first"], vec!["sh", "-c", "npm ci"], vec!["echo", "x y"]]);
        assert_eq!(d.extensions, ["a.b"]);
        let mut i = d.ignored;
        i.sort();
        assert_eq!(i, ["containerEnv.B", "features", "forwardPorts \"db:5432\"", "initializeCommand"]);
        assert!(devcontainer(r#"{"build": {}}"#, "x").is_err());
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("/a b'c"), r"'/a b'\''c'");
        let e = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(set_env(&[e("A", "1"), e("HOME", "/"), e("A", r#"x "y" \"#), e("N", "a\nb")]), r#"SetEnv="A=x \"y\" \\""#);
        assert_eq!(set_env(&[]), "");
        assert_eq!(name_for("My App_2.0!"), "my-app-2-0");
    }
}
