//! `--clone`: a new sandbox starts with a git repository. git runs in the guest,
//! so whatever the repository contains never touches this machine.

use crate::code::note;
use crate::config::FileConfig;
use crate::ops::Ops;
use crate::{Backend, Create};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::process::{Command, Stdio};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Repo {
    pub url: String,
    /// The only host that git needs.
    pub rule: String,
    pub dir: String,
    pub branch: Option<String>,
    pub depth: Option<u32>,
}

impl Repo {
    /// Options win over the settings file, but a branch in the file belongs to its repository.
    pub fn new(o: &Create, f: &FileConfig) -> Result<Option<Repo>> {
        let own = o.clone.is_none();
        let Some(url) = o.clone.as_ref().or(f.clone.as_ref()) else {
            ensure!(o.branch.is_none() && o.depth.is_none() && o.clone_dir.is_none(), "--branch, --depth and --clone-dir need --clone");
            return Ok(None);
        };
        let dir = o.clone_dir.as_ref().or(f.clone_dir.as_ref().filter(|_| own));
        let branch = o.branch.as_ref().or(f.branch.as_ref().filter(|_| own));
        parse(url, dir.map(|d| d.as_str()), branch.cloned(), o.depth.or(f.depth.filter(|_| own))).map(Some)
    }

    /// Start the sandbox and clone into it.
    pub fn fetch(&self, be: &Backend, name: &str) -> Result<()> {
        be.start(name)?;
        note(format!("cloning {} to {}", self.url, self.dir));
        let run = |root: bool, args: &[&str]| -> Result<Command> {
            let mut a: Vec<String> = ["exec", name, "--workdir=/", "--env=GIT_TERMINAL_PROMPT=0"].map(String::from).to_vec();
            a.extend(root.then(|| "--user=0".into()));
            a.push("--".into());
            a.extend(args.iter().map(|s| s.to_string()));
            let mut c = Ops { cluster: be.0.clone() }.command(&a)?;
            // Input belongs to the command that `boxvm run` starts later, and output to the name of the sandbox.
            c.stdin(Stdio::null());
            Ok(c)
        };
        let id = run(false, &["sh", "-c", "command -v git >/dev/null || exit 3; echo $(id -u):$(id -g)"])?.output()?;
        ensure!(id.status.code() != Some(3), "the image has no git; choose one that does, or clone on your machine and share the directory with -v");
        let id = String::from_utf8_lossy(&id.stdout).trim().to_string();
        ensure!(id.split_once(':').is_some_and(|(u, g)| u.parse::<u32>().is_ok() && g.parse::<u32>().is_ok()), "could not look up the user of the sandbox");
        ensure!(run(true, &["sh", "-c", r#"mkdir -p -- "$1" && chown "$2" -- "$1""#, "sh", &self.dir, &id])?.status()?.success(), "could not create {}", self.dir);
        let depth = self.depth.map(|d| format!("--depth={d}"));
        let branch = self.branch.as_ref().map(|b| format!("--branch={b}"));
        let mut git = vec!["git", "clone"];
        git.extend(depth.as_deref());
        git.extend(branch.as_deref());
        git.extend(["--", &self.url, &self.dir]);
        ensure!(run(false, &git)?.stdout(std::io::stderr()).status()?.success(),
            "git clone failed. If the repository is private, clone it on your machine and share the directory with -v");
        Ok(())
    }
}

fn parse(s: &str, dir: Option<&str>, branch: Option<String>, depth: Option<u32>) -> Result<Repo> {
    let plain = |s: &str| !s.is_empty() && !s.starts_with(['-', '.']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let url = match s.split_once('/') {
        Some((owner, repo)) if plain(owner) && plain(repo) => format!("https://github.com/{s}"),
        _ => s.to_string(),
    };
    let Some(rest) = url.strip_prefix("https://") else {
        bail!("cannot clone {s:?}: use https://HOST/PATH, or OWNER/REPO for GitHub. For SSH, clone on your machine and share the directory with -v");
    };
    ensure!(!rest.chars().any(|c| c.is_whitespace() || c.is_control() || "?#\\".contains(c)), "invalid address {s:?}");
    let (host, path) = rest.split_once('/').context("the address names no repository")?;
    // It would be stored in the sandbox.
    ensure!(!host.contains('@'), "the address must not contain a login");
    let (name, port) = host.split_once(':').unwrap_or((host, "443"));
    ensure!(plain(name) && port.parse::<u16>().is_ok_and(|p| p > 0), "invalid host {host:?}");
    let repo = path.trim_end_matches('/').rsplit('/').next().unwrap_or("").trim_end_matches(".git");
    ensure!(plain(repo) || dir.is_some(), "cannot tell the name of the repository from {s:?}; choose a directory with --clone-dir");
    let dir = dir.map_or_else(|| format!("/work/{repo}"), String::from);
    ensure!(dir.starts_with('/') && !dir.trim_matches('/').is_empty() && !dir.split('/').any(|p| p == ".."), "--clone-dir must be an absolute path in the sandbox");
    ensure!(!branch.as_deref().is_some_and(|b| b.is_empty() || b.starts_with('-')), "invalid branch");
    ensure!(depth != Some(0), "--depth must be at least 1");
    Ok(Repo { rule: format!("{name}:{port}"), dir, branch, depth, url })
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn addresses() {
        let p = |s: &str| parse(s, None, None, None);
        let r = p("https://git.example.com:8443/team/sub/app.git").unwrap();
        assert_eq!((r.rule.as_str(), r.dir.as_str()), ("git.example.com:8443", "/work/app"));
        let r = p("bigg01/boxvm").unwrap();
        assert_eq!((r.url.as_str(), r.rule.as_str(), r.dir.as_str()), ("https://github.com/bigg01/boxvm", "github.com:443", "/work/boxvm"));
        for bad in ["", "boxvm", "git@github.com:a/b.git", "ssh://github.com/a/b", "http://a.example/b", "file:///etc", "ext::sh -c id", "https://me:secret@github.com/a/b",
            "https://github.com", "https://github.com/", "https://github.com/a/..", "https://*.com/a", "https://a.example:0/b", "--upload-pack=x/y", "../b", "https://a.example/b c"] {
            assert!(p(bad).is_err(), "{bad}");
        }
        assert!(parse("a/b", Some("app"), None, None).is_err() && parse("a/b", Some("/a/../b"), None, None).is_err() && parse("a/b", Some("/"), None, None).is_err());
        assert!(parse("a/b", None, Some("--x".into()), None).is_err());
    }
}
