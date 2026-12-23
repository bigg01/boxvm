//! Profiles: reusable permissions and settings, in the format of `boxvm.toml`.
//!
//! A profile knows no project, so its `hide` and `protect` paths apply inside
//! every shared directory, where they exist.

use crate::config::{private_dir, FileConfig, DEFAULT_IMAGE};
use anyhow::{bail, ensure, Context, Result};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

macro_rules! builtin {
    ($($n:literal),*) => { &[$(($n, include_str!(concat!("../profiles/", $n, ".toml")))),*] };
}

const BUILTIN: &[(&str, &str)] = builtin!["agent", "aws", "azure", "browser", "claude", "gcp", "go", "hetzner", "java", "node", "offline", "python", "review", "rust"];

pub fn config_dir() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(d) => d,
        None => PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".config"),
    };
    Ok(base.join("boxvm"))
}

fn dir() -> Result<PathBuf> {
    Ok(config_dir()?.join("profiles"))
}

/// The text of a profile. Your own win over built-in ones.
pub fn text(name: &str) -> Result<String> {
    crate::config::valid_name(name)?;
    let p = dir()?.join(format!("{name}.toml"));
    match fs::read_to_string(&p) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BUILTIN.iter().find(|b| b.0 == name).map(|b| b.1.to_string())
            .with_context(|| format!("no profile named {name:?}; see `boxvm profile`")),
        Err(e) => Err(e).with_context(|| format!("reading {}", p.display())),
    }
}

pub fn load(name: &str) -> Result<FileConfig> {
    resolve(name, 0)
}

fn resolve(name: &str, depth: u8) -> Result<FileConfig> {
    ensure!(depth < 8, "profile {name:?} extends itself");
    let mut own: FileConfig = toml::from_str(&text(name)?).with_context(|| format!("in profile {name}"))?;
    let relative = |p: &String| !p.starts_with('/') && !p.starts_with("~/");
    ensure!(!own.mounts.iter().any(relative), "in profile {name}: mounts must start with / or ~/");
    ensure!(own.hide.iter().chain(&own.protect).all(|p| relative(p) && !p.split('/').any(|c| c == "..")), "in profile {name}: hide and protect must be relative paths");
    match own.profile.take() {
        Some(base) => Ok(resolve(&base, depth + 1)?.with(own)),
        None => Ok(own),
    }
}

/// What a list of templates shows.
#[derive(serde::Serialize, Clone, Debug, Default)]
pub struct Info {
    pub name: String,
    pub kind: &'static str,
    pub description: String,
    pub image: String,
    pub allow: Vec<String>,
}

pub fn all() -> Result<Vec<Info>> {
    let mut all: Vec<(String, &str)> = BUILTIN.iter().map(|b| (b.0.to_string(), "built-in")).collect();
    for e in fs::read_dir(dir()?).into_iter().flatten().flatten() {
        let f = e.file_name();
        if let Some(n) = f.to_str().and_then(|f| f.strip_suffix(".toml")) {
            all.retain(|a| a.0 != n);
            all.push((n.into(), "yours"));
        }
    }
    all.sort();
    Ok(all.into_iter().map(|(name, kind)| match (text(&name), load(&name)) {
        (Ok(t), Ok(c)) => Info {
            description: t.lines().next().and_then(|l| l.strip_prefix("# ")).unwrap_or("").into(),
            image: c.image.unwrap_or_else(|| DEFAULT_IMAGE.into()),
            allow: c.network.allow,
            name, kind,
        },
        (Err(e), _) | (_, Err(e)) => Info { description: format!("error: {e:#}"), name, kind, ..Default::default() },
    }).collect())
}

pub fn list() -> Result<()> {
    for p in all()? {
        println!("{:<12} {:<9} {}", p.name, p.kind, p.description);
    }
    Ok(())
}

/// Start a profile of your own, on top of another one if given.
pub fn new(name: &str, from: Option<String>) -> Result<()> {
    crate::config::valid_name(name)?;
    let base = match &from {
        Some(f) if f == name => bail!("a profile cannot extend itself"),
        Some(f) => { load(f)?; format!("# Starts from this profile. Lists below are added to it, other values replace it.\nprofile = \"{f}\"\n") }
        None => String::new(),
    };
    let p = private_dir(dir()?)?.join(format!("{name}.toml"));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&p).with_context(|| format!("creating {}", p.display()))?;
    write!(f, r#"# {name}: describe it here
{base}
# image = "docker.io/library/debian:trixie"
# memory = "4G"
# read_only = true                    # shared directories cannot be changed

# Inside every shared directory:
hide = [".env"]                       # looks empty to the sandbox
protect = [".git/hooks", ".git/config"]   # can be read but not changed

[network]
allow = []                            # for example "@pypi" or "api.example.com:443"
deny = []                             # wins over allow
"#)?;
    println!("{}", p.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_are_safe() {
        for (n, t) in BUILTIN {
            let c: FileConfig = toml::from_str(t).unwrap_or_else(|e| panic!("{n}: {e}"));
            assert!(t.starts_with("# "), "{n} has no description");
            assert!(c.mounts.is_empty() && c.hide.contains(&".env".into()) && c.protect.contains(&".git/hooks".into()), "{n}");
            let p = c.network.policy();
            assert_eq!(p.default, crate::policy::Action::Deny);
            p.compile().unwrap();
        }
    }
}
