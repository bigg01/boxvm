//! Remote machines: `boxvm --host NAME ...` runs the same program there over SSH.
//!
//! A machine is either yours (`host add`) or made by a provider plugin (`host
//! create`). Plugins are scripts that call a cloud's own command line tool, so
//! boxvm never sees those credentials. See docs/src/remote.md for the interface.

use crate::config::{data_dir, private_dir, replace, valid_name, Sandbox};
use crate::setup;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Host {
    pub name: String,
    /// None for a machine the user added.
    pub provider: Option<String>,
    /// How the provider knows it.
    #[serde(default)]
    pub id: String,
    pub address: String,
    pub port: Option<u16>,
    /// Who runs the sandboxes.
    pub user: String,
    /// Who installs things: root, or someone with sudo.
    #[serde(default)]
    pub admin: String,
    /// The process that is setting it up.
    #[serde(default)]
    pub pid: i32,
    /// Reachable with the user's own SSH setup, rather than with our key.
    pub own_key: bool,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    /// creating, ready or failed
    pub state: String,
    #[serde(default)]
    pub message: String,
}

fn dir() -> Result<PathBuf> {
    private_dir(data_dir()?.join("hosts"))
}

fn write(p: &Path, text: &[u8]) -> Result<()> {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?.write_all(text)?;
    replace(&tmp, p)
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn keypair(name: &str) -> Result<PathBuf> {
    let p = dir()?.join(name);
    let _lock = setup::lock(&dir()?.join("lock"))?;
    if !p.with_extension("pub").exists() {
        let _ = fs::remove_file(&p);
        setup::run(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "boxvm", "-f"]).arg(&p))?;
    }
    Ok(p)
}

/// These end up on ssh command lines and come from plugins or the user.
fn plain(what: &str, s: &str) -> Result<()> {
    ensure!(!s.is_empty() && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-:%".contains(&b)), "invalid {what} {s:?}");
    Ok(())
}

impl Host {
    pub fn load(name: &str) -> Result<Host> {
        valid_name(name)?;
        let b = fs::read(dir()?.join(format!("{name}.json"))).with_context(|| format!("no machine named {name:?}; see `boxvm host ls`"))?;
        let mut h: Host = serde_json::from_slice(&b).context("reading the machine's settings")?;
        if h.state == "creating" && nix::sys::signal::kill(nix::unistd::Pid::from_raw(h.pid), None).is_err() {
            (h.state, h.message) = ("failed".into(), "the setup was interrupted".into());
        }
        Ok(h)
    }

    fn save(&self) -> Result<()> {
        write(&dir()?.join(format!("{}.json", self.name)), &serde_json::to_vec_pretty(self)?)
    }

    pub fn all() -> Result<Vec<Host>> {
        let mut v: Vec<Host> = fs::read_dir(dir()?)?.flatten().filter_map(|e| Host::load(e.file_name().to_str()?.strip_suffix(".json")?).ok()).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    }

    fn ssh_as(&self, user: &str) -> Result<Command> {
        plain("address", &self.address)?;
        plain("user", user)?;
        let mut c = Command::new("ssh");
        let run = std::env::var("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
        c.args(["-o", "ControlMaster=no", "-o", &format!("ControlPath={run}/boxvm-ssh-%C"), "-o", "ServerAliveInterval=15", "-o", "ConnectTimeout=10", "-o", "LogLevel=ERROR", "-o", "ForwardAgent=no", "-o", "ForwardX11=no"]);
        if !self.own_key {
            // The address can change or be reused, so the key is stored under our own name.
            c.args(["-F", "none", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-o", "StrictHostKeyChecking=accept-new"]);
            c.arg("-o").arg(format!("UserKnownHostsFile=\"{}\"", dir()?.join(format!("{}.known_hosts", self.name)).display()));
            c.arg("-o").arg(format!("HostKeyAlias=boxvm-{}", self.name)).arg("-i").arg(keypair("key")?);
        }
        c.args(self.port.map(|p| format!("-p{p}")));
        c.args(["-l", user, "--", &self.address]);
        Ok(c)
    }

    /// One connection is kept open and shared, which makes later commands fast.
    /// It is started on its own, so that it holds on to nobody's output.
    fn connect(&self, user: &str) -> Result<()> {
        let with = |extra: &[&str]| -> Result<Command> {
            let c = self.ssh_as(user)?;
            let mut n = Command::new("ssh");
            n.args(extra).args(c.get_args());
            Ok(n)
        };
        let alive = with(&["-O", "check"])?.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().context("running ssh")?;
        if alive.success() {
            return Ok(());
        }
        let log = dir()?.join(format!("{}.ssh.log", self.name));
        // First option wins, so these override ControlMaster=no.
        let st = with(&["-f", "-N", "-o", "ControlMaster=auto", "-o", "ControlPersist=600"])?.stdin(Stdio::inherit()).stdout(Stdio::null()).stderr(fs::File::create(&log)?).status()?;
        if !st.success() {
            let hint = if self.provider.is_some() { format!("; if it is off: boxvm host start {}", self.name) } else { String::new() };
            bail!("cannot connect to {}: {}{hint}", self.name, fs::read_to_string(&log).unwrap_or_default().trim());
        }
        Ok(())
    }

    fn disconnect(&self) {
        let Ok(c) = self.ssh_as(&self.user) else { return };
        let _ = Command::new("ssh").args(["-O", "exit"]).args(c.get_args()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }

    /// boxvm on the machine.
    fn boxvm(&self, tty: bool, args: &[String]) -> Result<Command> {
        ensure!(self.state == "ready", "machine {} is not ready ({}{})", self.name, self.state, if self.message.is_empty() { String::new() } else { format!(": {}", self.message) });
        self.connect(&self.user)?;
        let c = self.ssh_as(&self.user)?;
        let mut n = Command::new("ssh");
        n.arg(if tty { "-tt" } else { "-T" }).args(c.get_args());
        n.arg(format!("BOXVM_REMOTE=1 exec \"$HOME/.local/bin/boxvm\" {}", args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")));
        Ok(n)
    }

    fn output(&self, args: &[&str], stdin: &[u8]) -> Result<String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut c = self.boxvm(false, &args)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let mut input = c.stdin.take().unwrap();
        let _ = input.write_all(stdin);
        drop(input);
        let o = c.wait_with_output()?;
        if !o.status.success() {
            let e = String::from_utf8_lossy(&o.stderr);
            bail!("{}", e.trim().trim_start_matches("boxvm: "));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into())
    }

    // ---- The same operations as on this machine or in a cluster ----

    pub fn create(&self, sb: &Sandbox, pull: bool) -> Result<()> {
        ensure!(sb.mounts.is_empty(), "directories of this machine cannot be shared with {}; use `boxvm --host={} code`, which copies the project, or `cp`", self.name, self.name);
        let args: &[&str] = if pull { &["__create", "--pull"] } else { &["__create"] };
        self.output(args, &serde_json::to_vec(sb)?).map(drop)
    }
    pub fn definition(&self, name: &str) -> Result<Sandbox> {
        valid_name(name)?;
        Ok(serde_json::from_str(&self.output(&["inspect", name], b"")?)?)
    }
    pub fn list(&self) -> Result<Vec<(Sandbox, String)>> {
        Ok(serde_json::from_str(&self.output(&["__list"], b"")?)?)
    }
    pub fn is_running(&self, name: &str) -> Result<bool> {
        self.list()?.into_iter().find(|(s, _)| s.name == name).map(|(_, st)| st == "running").with_context(|| format!("no sandbox named {name:?} on {}", self.name))
    }
    pub fn simple(&self, verb: &[&str], name: &str) -> Result<()> {
        valid_name(name)?;
        self.output(&[verb, &[name]].concat(), b"").map(drop)
    }
    /// Does not return on success: ssh takes over the process.
    pub fn exec(&self, tty: bool, args: &[String]) -> Result<i32> {
        Err(self.boxvm(tty, args)?.exec()).context("running ssh")
    }
    pub fn exec_wait(&self, tty: bool, args: &[String]) -> Result<i32> {
        Ok(self.boxvm(tty, args)?.status().context("running ssh")?.code().unwrap_or(255))
    }
    pub fn edit(&self, args: &[String]) -> Result<()> {
        self.output(&args.iter().map(String::as_str).collect::<Vec<_>>(), b"").map(drop)
    }

    // ---- Life of the machine ----

    /// Install what boxvm needs, and this same program.
    fn set_up(&mut self) -> Result<()> {
        let admin = &self.admin.clone();
        (self.state, self.pid) = ("creating".into(), std::process::id() as i32);
        self.message.clear();
        self.save()?;
        eprintln!("boxvm: setting up {}", self.name);
        self.user = if admin == "root" { "boxvm".into() } else { admin.into() };
        self.connect(admin)?;
        let mut c = Command::new("ssh");
        let sudo = if admin == "root" { "" } else { "sudo " };
        // sudo may ask for a password, which needs a terminal.
        c.arg(if admin != "root" && crate::client::interactive() { "-tt" } else { "-T" }).args(self.ssh_as(admin)?.get_args());
        c.arg(format!("{sudo}sh -c {} sh {}", quote(PREPARE), quote(&self.user)));
        let st = c.stdin(Stdio::inherit()).stdout(std::io::stderr()).status()?;
        ensure!(st.success(), "setting up {} failed", self.name);
        self.disconnect(); // group membership only counts for new logins
        self.connect(&self.user)?;
        self.install()?;
        self.state = "ready".into();
        self.message.clear();
        self.save()
    }

    /// Keep the reason of a failure, for those who only see the list.
    fn set_up_or_note(&mut self) -> Result<()> {
        let r = self.set_up();
        if let Err(e) = &r {
            (self.state, self.message) = ("failed".into(), format!("{e:#}"));
            self.save()?;
        }
        r
    }

    /// Copy this program over and let it fetch its kernel.
    fn install(&self) -> Result<()> {
        let mut c = Command::new("ssh");
        c.arg("-T").args(self.ssh_as(&self.user)?.get_args());
        c.arg(r#"set -e; b=$HOME/.local/bin; mkdir -p "$b"; cat > "$b/.boxvm.new"; chmod 755 "$b/.boxvm.new"; mv "$b/.boxvm.new" "$b/boxvm"; "$b/boxvm" setup >&2"#);
        let st = c.stdin(fs::File::open("/proc/self/exe")?).status()?;
        ensure!(st.success(), "installing boxvm on {} failed", self.name);
        Ok(())
    }

    fn plugin(&self, action: &str, user_data: Option<&Path>) -> Result<Value> {
        let name = self.provider.as_deref().context("this machine was added by you, so boxvm cannot do that")?;
        let p = Provider::load(name)?;
        let mut c = p.command(action, &self.id)?;
        for (k, d, _) in &p.options {
            c.env(format!("OPT_{k}"), self.options.get(k).unwrap_or(d));
        }
        c.env("BOXVM_NAME", &self.name).env("BOXVM_PUBLIC_KEY", fs::read_to_string(keypair("key")?.with_extension("pub"))?.trim());
        c.envs(user_data.map(|u| ("BOXVM_USER_DATA", u)));
        let o = c.stdin(Stdio::null()).stderr(Stdio::piped()).stdout(Stdio::piped()).spawn().with_context(|| format!("running provider {name}"))?.wait_with_output()?;
        let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        if action != "status" {
            eprint!("{err}");
        }
        if !o.status.success() {
            let tail: Vec<&str> = err.trim().lines().rev().take(4).collect();
            bail!("{name}: {}", tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
        }
        if action == "status" {
            return Ok(json!(out.trim()));
        }
        // Tools may print other things first.
        Ok(out.trim().lines().last().and_then(|l| serde_json::from_str(l).ok()).unwrap_or_default())
    }

    pub fn start(&mut self) -> Result<()> {
        self.disconnect();
        if let Some(a) = self.plugin("start", None)?["address"].as_str() {
            self.address = a.into();
            self.save()?;
        }
        self.wait(&self.user)
    }

    pub fn stop(&self) -> Result<()> {
        self.disconnect();
        self.plugin("stop", None).map(drop)
    }

    /// Delete a machine that we made; only forget one that was there before.
    pub fn remove(&self) -> Result<()> {
        // Before the provider has told us the id, we could not delete the machine.
        ensure!(self.state != "creating", "{} is still being created", self.name);
        if self.provider.is_some() && self.id.is_empty() {
            eprintln!("boxvm: creating {} was interrupted; check at the provider whether boxvm-{} exists there", self.name, self.name);
        }
        self.disconnect();
        if self.provider.is_some() && !self.id.is_empty() {
            self.plugin("delete", None)?;
        }
        self.forget()
    }

    fn forget(&self) -> Result<()> {
        for e in ["json", "known_hosts", "ssh.log", "log"] {
            let _ = fs::remove_file(dir()?.join(format!("{}.{e}", self.name)));
        }
        Ok(())
    }

    fn wait(&self, user: &str) -> Result<()> {
        let t = Instant::now();
        let limit = Duration::from_secs(std::env::var("BOXVM_TEST_WAIT").ok().and_then(|s| s.parse().ok()).unwrap_or(300));
        loop {
            match self.connect(user) {
                Ok(()) => return Ok(()),
                Err(e) if t.elapsed() > limit => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_secs(2)),
            }
        }
    }

    /// running, stopped or whatever the provider calls it.
    pub fn status(&self) -> String {
        if self.state != "ready" {
            return self.state.clone();
        }
        if self.provider.is_some() {
            return match self.plugin("status", None) {
                Ok(v) => match v.as_str().unwrap_or("").to_lowercase().as_str() {
                    "running" | "vm running" | "ready" => "running".into(),
                    "stopped" | "terminated" | "vm deallocated" | "vm stopped" => "stopped".into(),
                    s => s.chars().filter(|c| !c.is_control()).take(30).collect(),
                },
                Err(_) => "unknown".into(),
            };
        }
        if self.connect(&self.user).is_ok() { "running" } else { "unreachable" }.into()
    }

    pub fn to_json(&self) -> Value {
        json!({"name": self.name, "provider": self.provider, "address": self.address, "state": self.state, "message": self.message, "status": self.status()})
    }
}

/// Runs as root on the machine; $1 is who will run the sandboxes.
const PREPARE: &str = r#"
set -e
fail() { echo "boxvm: $*" >&2; exit 1; }
[ "$(uname -m)" = x86_64 ] || fail "this machine is not x86-64"
# Installing QEMU from Debian here would remove Proxmox itself.
if command -v pveversion >/dev/null; then fail "this is a Proxmox host; create a VM on it instead: boxvm host create NAME --provider proxmox"; fi
if command -v cloud-init >/dev/null; then cloud-init status --wait >/dev/null 2>&1 || true; fi
modprobe kvm_intel 2>/dev/null || modprobe kvm_amd 2>/dev/null || true
[ -e /dev/kvm ] || fail "this machine has no /dev/kvm: it offers no hardware virtualization, or it is switched off in the firmware"
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
  apt() { o=$(apt-get -qqy -o DPkg::Lock::Timeout=300 -o Dpkg::Use-Pty=0 "$@" 2>&1) || fail "apt-get $1 failed: $(echo "$o" | tail -n 5)"; }
  apt update
  apt --no-remove --no-install-recommends install qemu-system-x86 qemu-utils virtiofsd bubblewrap podman uidmap e2fsprogs tar passt slirp4netns dbus-user-session ca-certificates
  modprobe vhost_vsock 2>/dev/null || { apt --no-remove install "linux-modules-extra-$(uname -r)"; modprobe vhost_vsock; }
elif command -v dnf >/dev/null; then
  dnf install -qy qemu-system-x86-core qemu-img virtiofsd bubblewrap podman e2fsprogs tar >/dev/null
  modprobe vhost_vsock
else
  fail "only systems with apt or dnf are supported"
fi
{ lsmod | grep -o '^kvm_[a-z]*' | head -1; echo vhost_vsock; } > /etc/modules-load.d/boxvm.conf
if [ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]; then
  # Ubuntu blocks this for ordinary programs, and bubblewrap needs it.
  echo kernel.apparmor_restrict_unprivileged_userns=0 > /etc/sysctl.d/90-boxvm.conf
  sysctl -q -p /etc/sysctl.d/90-boxvm.conf
fi
getent group kvm >/dev/null || groupadd -r kvm
if ! id "$1" >/dev/null 2>&1; then
  useradd -m -s /bin/bash "$1"
  install -d -m 700 -o "$1" -g "$1" "/home/$1/.ssh"
  # cloud-init may have put a restriction in front of root's key.
  sed 's/^.*\(ssh-[a-z0-9]* \|ecdsa-\)/\1/' /root/.ssh/authorized_keys > "/home/$1/.ssh/authorized_keys"
  chown "$1:$1" "/home/$1/.ssh/authorized_keys"; chmod 600 "/home/$1/.ssh/authorized_keys"
fi
usermod -aG kvm "$1"
loginctl enable-linger "$1"
udevadm control --reload; udevadm trigger /dev/kvm /dev/vhost-vsock 2>/dev/null || true
"#;

// ---- Providers ----

pub struct Provider {
    pub name: String,
    pub title: String,
    pub note: String,
    needs: Vec<String>,
    env: Vec<String>,
    /// (name, default, help)
    pub options: Vec<(String, String, String)>,
    /// A script of ours, or the user's executable.
    source: Result<&'static str, PathBuf>,
}

const BUILTIN: &[(&str, &str)] = &[
    ("aws", include_str!("../providers/aws.sh")),
    ("azure", include_str!("../providers/azure.sh")),
    ("gcp", include_str!("../providers/gcp.sh")),
    ("hetzner", include_str!("../providers/hetzner.sh")),
    ("proxmox", include_str!("../providers/proxmox.sh")),
];

fn plugin_dir() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(d) => d,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".config"),
    };
    Ok(base.join("boxvm/providers"))
}

impl Provider {
    pub fn load(name: &str) -> Result<Provider> {
        valid_name(name)?;
        let own = plugin_dir()?.join(name);
        let (text, source) = if own.is_file() {
            (String::from_utf8_lossy(&fs::read(&own)?).into_owned(), Err(own))
        } else {
            let b = BUILTIN.iter().find(|b| b.0 == name).with_context(|| format!("no provider named {name:?}; see `boxvm host providers`"))?;
            (b.1.to_string(), Ok(b.1))
        };
        let get = |k: &str| text.lines().filter_map(|l| l.strip_prefix("# ")?.strip_prefix(k)?.strip_prefix(": ").map(str::to_string)).collect::<Vec<_>>();
        let words = |k: &str| get(k).join(" ").split_whitespace().map(String::from).collect::<Vec<_>>();
        let options = get("option").iter().filter_map(|o| {
            let (kv, help) = o.split_once(" | ").unwrap_or((o, ""));
            let (k, v) = kv.split_once('=')?;
            k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_').then(|| (k.to_string(), v.trim().to_string(), help.to_string()))
        }).collect();
        Ok(Provider { name: name.into(), title: get("title").pop().unwrap_or(name.into()), note: get("note").join(" "), needs: words("needs"), env: words("env"), options, source })
    }

    pub fn all() -> Result<Vec<Provider>> {
        let mut names: Vec<String> = BUILTIN.iter().map(|b| b.0.into()).collect();
        for e in fs::read_dir(plugin_dir()?).into_iter().flatten().flatten() {
            if e.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) {
                names.extend(e.file_name().to_str().map(String::from));
            }
        }
        names.sort();
        names.dedup();
        Ok(names.iter().filter_map(|n| Provider::load(n).ok()).collect())
    }

    /// Settings from NAME.env, for programs that are not started from a shell.
    fn settings(&self) -> Result<BTreeMap<String, String>> {
        let t = fs::read_to_string(plugin_dir()?.join(format!("{}.env", self.name))).unwrap_or_default();
        Ok(t.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().into(), v.trim().trim_matches(['"', '\'']).into())).collect())
    }

    /// Why it cannot be used right now.
    pub fn missing(&self) -> Option<String> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let tools: Vec<_> = self.needs.iter().filter(|n| !std::env::split_paths(&path).any(|d| d.join(n).is_file())).cloned().collect();
        if !tools.is_empty() {
            return Some(format!("needs {} in PATH", tools.join(" and ")));
        }
        let set = self.settings().unwrap_or_default();
        let vars: Vec<_> = self.env.iter().filter(|k| std::env::var_os(k).is_none() && !set.contains_key(*k)).cloned().collect();
        (!vars.is_empty()).then(|| format!("{} not set", vars.join(" and ")))
    }

    fn command(&self, action: &str, id: &str) -> Result<Command> {
        if let Some(m) = self.missing() {
            bail!("provider {}: {m}", self.name);
        }
        let mut c = match &self.source {
            Ok(script) => {
                let mut c = Command::new("sh");
                c.args(["-c", script, &self.name]);
                c
            }
            Err(p) => Command::new(p),
        };
        c.args([action, id]);
        for (k, v) in self.settings()? {
            if std::env::var_os(&k).is_none() {
                c.env(k, v);
            }
        }
        Ok(c)
    }

    pub fn to_json(&self) -> Value {
        json!({"name": self.name, "title": self.title, "note": self.note, "missing": self.missing(),
            "options": self.options.iter().map(|(n, d, h)| json!({"name": n, "default": d, "help": h})).collect::<Vec<_>>()})
    }
}

/// First-boot settings: our key for root, and a host key we know, so that the
/// first connection is already verified.
fn user_data(name: &str) -> Result<PathBuf> {
    let host_key = keypair(&format!("hostkey-{name}"))?;
    let public = fs::read_to_string(host_key.with_extension("pub"))?;
    let private = fs::read_to_string(&host_key)?.lines().map(|l| format!("    {l}\n")).collect::<String>();
    let key = fs::read_to_string(keypair("key")?.with_extension("pub"))?;
    let p = dir()?.join(format!("{name}.user-data"));
    write(&p, format!("#cloud-config\ndisable_root: false\nusers:\n  - default\n  - name: root\n    lock_passwd: true\n    ssh_authorized_keys: [\"{}\"]\nssh_deletekeys: true\nssh_keys:\n  ed25519_private: |\n{private}  ed25519_public: \"{}\"\n", key.trim(), public.trim()).as_bytes())?;
    Ok(p)
}

fn free(name: &str) -> Result<()> {
    valid_name(name)?;
    ensure!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && name.len() <= 30 && !name.ends_with('-'), "machine names may have up to 30 lowercase letters, digits and '-'");
    ensure!(!dir()?.join(format!("{name}.json")).exists(), "machine {name} already exists");
    Ok(())
}

/// Use a machine that is already there: [user@]address[:port]
pub fn add(name: &str, target: &str) -> Result<()> {
    // Trying again after a mistake is fine.
    if !Host::load(name).is_ok_and(|h| h.provider.is_none() && h.state == "failed") {
        free(name)?;
    }
    let (admin, rest) = match target.split_once('@') {
        Some((u, r)) => (u.to_string(), r),
        None => (std::env::var("USER").context("give the user too: USER@ADDRESS")?, target),
    };
    let (address, port) = match rest.rsplit_once(':') {
        Some((a, p)) if !a.contains(':') => (a, Some(p.parse().context("invalid port")?)),
        _ => (rest, None),
    };
    let mut h = Host { name: name.into(), address: address.into(), port, own_key: true, admin, ..Default::default() };
    h.set_up_or_note()
}

pub fn create(name: &str, provider: &str, options: BTreeMap<String, String>) -> Result<()> {
    free(name)?;
    let p = Provider::load(provider)?;
    if let Some(k) = options.keys().find(|k| !p.options.iter().any(|o| o.0 == **k)) {
        bail!("provider {provider} has no option {k:?}; it has: {}", p.options.iter().map(|o| o.0.as_str()).collect::<Vec<_>>().join(", "));
    }
    if let Some(m) = p.missing() {
        bail!("provider {provider}: {m}");
    }
    let mut h = Host { name: name.into(), provider: Some(provider.into()), user: "boxvm".into(), admin: "root".into(), options, state: "creating".into(), pid: std::process::id() as i32, ..Default::default() };
    h.save()?;
    let r = (|| {
        eprintln!("boxvm: creating {name} at {}", p.title);
        let data = user_data(name)?;
        let v = h.plugin("create", Some(&data))?;
        h.id = v["id"].as_str().context("the provider returned no id")?.into();
        h.address = v["address"].as_str().unwrap_or("").into();
        h.port = v["port"].as_u64().map(|p| p as u16);
        h.own_key = v["own_key"] == true;
        h.save()?; // from here on, `host rm` can delete it
        if v["host_key"] == true {
            let k = fs::read_to_string(dir()?.join(format!("hostkey-{name}.pub")))?;
            write(&dir()?.join(format!("{name}.known_hosts")), format!("boxvm-{name} {k}").as_bytes())?;
        }
        eprintln!("boxvm: waiting for {} to boot", h.address);
        h.wait("root")?;
        h.set_up()
    })();
    for f in [format!("{name}.user-data"), format!("hostkey-{name}"), format!("hostkey-{name}.pub")] {
        let _ = fs::remove_file(dir()?.join(f)); // the machine has them now
    }
    if let Err(e) = &r {
        if h.id.is_empty() {
            h.state = "failed".into();
            h.forget()?; // the plugin cleaned up after itself
        } else {
            (h.state, h.message) = ("failed".into(), format!("{e:#}"));
            h.save()?;
            eprintln!("boxvm: the machine exists and may cost money. Try again with `boxvm host setup {name}` or delete it with `boxvm host rm {name}`");
        }
    }
    r
}

/// Update boxvm there, or finish a setup that failed.
pub fn update(name: &str) -> Result<()> {
    let mut h = Host::load(name)?;
    if h.state == "ready" {
        h.connect(&h.user)?;
        return h.install();
    }
    ensure!(h.state == "failed", "{name} is still being created");
    ensure!(!h.address.is_empty(), "{name} was never created; remove it with `boxvm host rm {name}`");
    h.wait(&h.admin)?;
    h.set_up_or_note()
}

/// Every machine, with its state asked for at the same time.
pub fn list_json() -> Result<Vec<Value>> {
    let t: Vec<_> = Host::all()?.into_iter().map(|h| std::thread::spawn(move || h.to_json())).collect();
    Ok(t.into_iter().filter_map(|t| t.join().ok()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_describe_themselves() {
        for (n, t) in BUILTIN {
            let p = Provider::load(n).unwrap();
            assert!(!p.needs.is_empty() && !p.note.is_empty() && p.title != *n && !p.options.is_empty(), "{n}");
            // Every option a script reads must be declared, or it would be unset.
            for w in t.split("OPT_").skip(1) {
                let k: String = w.chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
                assert!(p.options.iter().any(|o| o.0 == k), "{n}: {k}");
            }
            assert!(Command::new("sh").args(["-n", "-c", t]).status().unwrap().success(), "{n}");
        }
        assert!(plain("address", "-oProxyCommand=x").is_err() && plain("address", "a b").is_err() && plain("address", "2001:db8::1").is_ok());
    }
}
