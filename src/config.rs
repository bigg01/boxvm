//! Sandbox definitions, `boxvm.toml`, and where state lives on disk.

use crate::policy::{Action, Policy};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const DEFAULT_IMAGE: &str = "docker.io/library/buildpack-deps:trixie-scm";

/// Contents of `boxvm.toml`. Relative paths are relative to the file.
#[derive(Deserialize, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct FileConfig {
    /// Profile to start from.
    pub profile: Option<String>,
    pub image: Option<String>,
    pub cpus: Option<u32>,
    pub memory: Option<String>,
    pub disk: Option<String>,
    pub user: Option<String>,
    pub workdir: Option<String>,
    pub mounts: Vec<String>,
    /// Make every shared directory read-only.
    pub read_only: bool,
    pub hide: Vec<String>,
    pub protect: Vec<String>,
    pub ports: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
    /// Such as `30m` or `never`.
    pub idle_timeout: Option<String>,
    /// MCP plugins. Only from a template, never from a project.
    pub mcp: Vec<String>,
    pub network: NetConfig,
}

#[derive(Deserialize, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct NetConfig {
    pub default: Option<Action>,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

impl NetConfig {
    pub fn policy(self) -> Policy {
        Policy { default: self.default.unwrap_or_default(), allow: self.allow, deny: self.deny }
    }
}

impl FileConfig {
    /// Put `top` over this: its values win, and its lists are added.
    pub fn with(mut self, top: FileConfig) -> FileConfig {
        fn add(a: &mut Vec<String>, b: Vec<String>) {
            for x in b {
                if !a.contains(&x) {
                    a.push(x);
                }
            }
        }
        for (a, b) in [(&mut self.image, top.image), (&mut self.memory, top.memory), (&mut self.disk, top.disk), (&mut self.user, top.user), (&mut self.workdir, top.workdir), (&mut self.idle_timeout, top.idle_timeout)] {
            *a = b.or(a.take());
        }
        for (a, b) in [(&mut self.mounts, top.mounts), (&mut self.hide, top.hide), (&mut self.protect, top.protect), (&mut self.ports, top.ports), (&mut self.mcp, top.mcp),
            (&mut self.network.allow, top.network.allow), (&mut self.network.deny, top.network.deny)] {
            add(a, b);
        }
        self.cpus = top.cpus.or(self.cpus);
        self.read_only |= top.read_only;
        self.env.extend(top.env);
        self.network.default = top.network.default.or(self.network.default);
        self
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Mount {
    pub source: PathBuf,
    pub target: String,
    pub read_only: bool,
    /// Relative paths inside `source` that the guest sees as empty.
    pub hide: Vec<PathBuf>,
    /// Relative paths inside `source` that the guest cannot modify.
    pub protect: Vec<PathBuf>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Port {
    pub bind: std::net::IpAddr,
    pub host: u16,
    pub guest: u16,
}

/// A fully resolved sandbox, stored as `sandbox.json`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Sandbox {
    pub name: String,
    pub image: String,
    pub cpus: u32,
    pub memory_mib: u64,
    pub disk_mib: u64,
    pub user: Option<String>,
    /// The uid of `user` in the image, if it could be looked up.
    #[serde(default)]
    pub share_uid: Option<u32>,
    pub workdir: Option<String>,
    pub env: Vec<(String, String)>,
    pub mounts: Vec<Mount>,
    pub ports: Vec<Port>,
    /// Stop after this long without activity; 0 is never.
    #[serde(default)]
    pub idle_secs: Option<u64>,
    /// MCP plugins it may use; see `gateway.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<String>,
    pub network: Policy,
}

pub const DEFAULT_IDLE_SECS: u64 = 15 * 60;

/// `90s`, `15m`, `2h`, `1d` or `never`, in seconds.
pub fn parse_idle(s: &str) -> Result<u64> {
    let s = s.trim();
    if s == "never" {
        return Ok(0);
    }
    let unit = match s.chars().last() {
        Some('s') => 1,
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => 86400,
        _ => 0,
    };
    let n = s.get(..s.len().saturating_sub(1)).and_then(|n| n.parse::<u64>().ok()).and_then(|n| n.checked_mul(unit)).unwrap_or(0);
    if n == 0 {
        bail!("invalid idle timeout {s:?}: use a time such as 30m or 2h, or `never`");
    }
    Ok(n)
}

pub fn show_idle(secs: u64) -> String {
    match secs {
        0 => "never".into(),
        n if n % 86400 == 0 => format!("{}d", n / 86400),
        n if n % 3600 == 0 => format!("{}h", n / 3600),
        n if n % 60 == 0 => format!("{}m", n / 60),
        n => format!("{n}s"),
    }
}

pub fn data_dir() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_DATA_HOME") {
        Some(d) if Path::new(&d).is_absolute() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".local/share"),
    };
    private_dir(base.join("boxvm"))
}

pub fn runtime_dir(name: &str) -> Result<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set (no user session?)")?;
    private_dir(PathBuf::from(base).join("boxvm").join(name))
}

pub fn private_dir(p: PathBuf) -> Result<PathBuf> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&p).with_context(|| format!("creating {}", p.display()))?;
    Ok(p)
}

pub fn valid_name(n: &str) -> Result<()> {
    let ok = !n.is_empty()
        && n.len() <= 40
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !n.starts_with(['-', '_']);
    if !ok {
        bail!("invalid sandbox name {n:?}: use up to 40 letters, digits, '-' or '_'");
    }
    Ok(())
}

pub fn sandbox_dir(name: &str) -> Result<PathBuf> {
    valid_name(name)?;
    Ok(data_dir()?.join("sandboxes").join(name))
}

/// Move a finished file into place so that it survives a power failure: without
/// syncing first, a crash can leave the new name with empty content.
pub fn replace(tmp: &Path, dest: &Path) -> Result<()> {
    fs::File::open(tmp)?.sync_all()?;
    fs::rename(tmp, dest)?;
    sync_dir(dest.parent().context("path has no directory")?)
}

pub fn sync_dir(dir: &Path) -> Result<()> {
    Ok(fs::File::open(dir)?.sync_all()?)
}

impl Sandbox {
    pub fn load(name: &str) -> Result<Sandbox> {
        let p = sandbox_dir(name)?.join("sandbox.json");
        let b = fs::read(&p).with_context(|| format!("no sandbox named {name:?}"))?;
        serde_json::from_slice(&b).with_context(|| format!("parsing {}", p.display()))
    }

    pub fn idle(&self) -> u64 {
        self.idle_secs.unwrap_or(DEFAULT_IDLE_SECS)
    }

    /// Fill in the default for a new sandbox. An ephemeral one would lose its
    /// disk when it stops, so it only does that if someone asked for it.
    pub fn settle_idle(&mut self, ephemeral: bool) -> Result<()> {
        if self.idle_secs.is_none() {
            self.idle_secs = Some(match std::env::var("BOXVM_IDLE_TIMEOUT") {
                _ if ephemeral => 0,
                Ok(v) if !v.is_empty() => parse_idle(&v).context("in BOXVM_IDLE_TIMEOUT")?,
                _ => DEFAULT_IDLE_SECS,
            });
        }
        Ok(())
    }

    /// Atomic, because a running daemon re-reads this for every connection.
    pub fn save(&self) -> Result<()> {
        let dir = private_dir(sandbox_dir(&self.name)?)?;
        let tmp = dir.join(format!(".sandbox.json.{}", std::process::id()));
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        serde_json::to_writer_pretty(&mut f, self)?;
        replace(&tmp, &dir.join("sandbox.json"))
    }

    /// The numeric uid shared files should appear to belong to in the guest.
    pub fn share_uid(&self) -> u32 {
        if let Some(u) = self.share_uid {
            return u;
        }
        let u = self.user.as_deref().unwrap_or("0");
        u.split(':').next().and_then(|u| u.parse().ok()).unwrap_or(0)
    }
}

pub fn parse_size_mib(s: &str) -> Result<u64> {
    let l = s.trim().to_ascii_lowercase();
    let l = l.trim_end_matches('b').trim_end_matches('i');
    let (n, mul) = match l.strip_suffix('g') {
        Some(n) => (n, 1024),
        None => (l.strip_suffix('m').with_context(|| format!("size {s:?} needs a unit, e.g. 512M or 4G"))?, 1),
    };
    let n: u64 = n.trim().parse().with_context(|| format!("invalid size {s:?}"))?;
    n.checked_mul(mul).filter(|n| (1..=64 << 20).contains(n)).with_context(|| format!("size {s:?} is out of range"))
}

/// `[bind:]host[:guest]`; binds to loopback unless told otherwise.
pub fn parse_port(s: &str) -> Result<Port> {
    let bad = || format!("invalid port mapping {s:?}; expected [bind-address:]host-port[:guest-port]");
    let mut parts: Vec<&str> = s.rsplitn(3, ':').collect();
    parts.reverse();
    let mut bind = "127.0.0.1".parse().unwrap();
    if parts.len() == 3 {
        bind = parts.remove(0).trim_matches(['[', ']']).parse().with_context(bad)?;
    }
    let host = parts[0].parse().with_context(bad)?;
    let guest = parts.last().unwrap().parse().with_context(bad)?;
    Ok(Port { bind, host, guest })
}

/// `source[:target][:ro|:rw]`; the target defaults to the same path as on the host.
pub fn parse_mount(s: &str, base: &Path) -> Result<Mount> {
    let mut parts: Vec<&str> = s.split(':').collect();
    let read_only = match parts.last() {
        Some(&"ro") => { parts.pop(); true }
        Some(&"rw") => { parts.pop(); false }
        _ => false,
    };
    if parts.is_empty() || parts.len() > 2 || parts[0].is_empty() {
        bail!("invalid mount {s:?}; expected host-dir[:guest-dir][:ro]");
    }
    let source = resolve(parts[0], base)?;
    if !source.is_dir() {
        bail!("{} is not a directory; only directories can be mounted", source.display());
    }
    let target = match parts.get(1) {
        Some(t) => t.to_string(),
        None => source.to_str().context("mount path is not UTF-8")?.to_string(),
    };
    let t = Path::new(&target);
    if !t.is_absolute() || t.components().any(|c| c == std::path::Component::ParentDir) || t.parent().is_none() {
        bail!("mount target {target:?} must be an absolute path other than /");
    }
    Ok(Mount { source, target, read_only, hide: vec![], protect: vec![] })
}

pub fn resolve(p: &str, base: &Path) -> Result<PathBuf> {
    let p = match p.strip_prefix("~/") {
        Some(r) => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(r),
        None => base.join(p),
    };
    p.canonicalize().with_context(|| format!("resolving {}", p.display()))
}

/// Attach hide/protect paths to every mount that exposes them.
pub fn attach_paths(mounts: &mut [Mount], hide: &[PathBuf], protect: &[PathBuf]) -> Result<()> {
    for (paths, what) in [(hide, "hide"), (protect, "protect")] {
        for p in paths {
            let mut hit = false;
            for m in mounts.iter_mut() {
                match p.strip_prefix(&m.source) {
                    Ok(r) if !r.as_os_str().is_empty() => {
                        hit = true;
                        let list = if what == "hide" { &mut m.hide } else { &mut m.protect };
                        list.push(r.to_path_buf());
                    }
                    _ => {}
                }
            }
            if !hit {
                bail!("cannot {what} {}: it is not inside any mounted directory", p.display());
            }
        }
    }
    Ok(())
}

/// boxvm's own state holds the policies, so a sandbox must never see it.
pub fn guard_state(mounts: &mut [Mount], state: &Path) -> Result<()> {
    for m in mounts {
        if m.source.starts_with(state) {
            bail!("refusing to mount boxvm's own directory {}", state.display());
        }
        if let Ok(r) = state.strip_prefix(&m.source) {
            m.hide.push(r.to_path_buf());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_times() {
        for (s, n) in [("90s", 90), ("15m", 900), ("2h", 7200), ("1d", 86400), ("never", 0)] {
            assert_eq!(parse_idle(s).unwrap(), n);
            assert_eq!(parse_idle(&show_idle(n)).unwrap(), n);
        }
        for s in ["", "15", "0m", "-1m", "m", "1.5h", "99999999999999999999d", "9999999999999999999d", "5€"] {
            assert!(parse_idle(s).is_err(), "{s}");
        }
    }

    #[test]
    fn sizes_and_ports() {
        assert_eq!(parse_size_mib("4G").unwrap(), 4096);
        assert_eq!(parse_size_mib("512MiB").unwrap(), 512);
        assert!(parse_size_mib("12").is_err());
        assert!(parse_size_mib("0G").is_err());
        let p = parse_port("8080:80").unwrap();
        assert_eq!((p.bind.to_string().as_str(), p.host, p.guest), ("127.0.0.1", 8080, 80));
        assert_eq!(parse_port("0.0.0.0:1:2").unwrap().bind.to_string(), "0.0.0.0");
        assert_eq!(parse_port("99").unwrap().guest, 99);
        assert!(parse_port("a:b").is_err());
    }

    #[test]
    fn mounts() {
        let b = Path::new("/usr");
        let m = parse_mount("bin:/x:ro", b).unwrap();
        assert!(m.read_only && m.target == "/x");
        assert_eq!(parse_mount(".", b).unwrap().target, "/usr");
        assert!(parse_mount(".:/", b).is_err());
        assert!(parse_mount(".:/a/../..", b).is_err());
        assert!(parse_mount("/etc/passwd", b).is_err());
        let mut ms = [parse_mount(".", b).unwrap()];
        guard_state(&mut ms, Path::new("/usr/share/boxvm")).unwrap();
        assert_eq!(ms[0].hide, [PathBuf::from("share/boxvm")]);
        assert!(guard_state(&mut ms, Path::new("/")).is_err());
        assert!(attach_paths(&mut ms, &["/etc/passwd".into()], &[]).is_err());
    }
}
