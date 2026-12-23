//! Sandbox operations for programs: used by the web UI and the MCP server.
//! Everything goes through the CLI, so local and Kubernetes behave the same.

use crate::place::Place;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

#[derive(Clone)]
pub struct Ops {
    pub cluster: Option<Place>,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct CreateReq {
    pub name: String,
    pub profile: Option<String>,
    pub image: Option<String>,
    pub cpus: Option<u32>,
    pub memory: Option<String>,
    pub disk: Option<String>,
    pub user: Option<String>,
    pub workdir: Option<String>,
    pub mounts: Vec<String>,
    pub hide: Vec<String>,
    pub protect: Vec<String>,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
    pub net: Option<String>,
    pub ports: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub idle_timeout: Option<String>,
    pub clone: Option<String>,
    pub branch: Option<String>,
    pub depth: Option<u32>,
    pub clone_dir: Option<String>,
    /// Contents of a `boxvm.toml`; the fields above win or are added.
    pub config: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
    pub truncated: bool,
    pub timed_out: bool,
}

#[derive(Default)]
pub struct Exec {
    pub argv: Vec<String>,
    pub workdir: Option<String>,
    pub user: Option<String>,
    pub env: BTreeMap<String, String>,
    pub stdin: Vec<u8>,
    pub timeout: Option<Duration>,
}

const OUTPUT_CAP: usize = 1 << 20;
pub const FILE_CAP: usize = 64 << 20;

struct Raw {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    code: i32,
    truncated: bool,
    timed_out: bool,
}

/// Keep the first bytes and drain the rest, so that the writer never blocks.
async fn read_capped(mut r: impl AsyncRead + Unpin, cap: usize) -> (Vec<u8>, bool) {
    let (mut out, mut buf, mut cut) = (vec![], vec![0; 32 << 10], false);
    while let Ok(n @ 1..) = r.read(&mut buf).await {
        let keep = n.min(cap - out.len());
        out.extend(&buf[..keep]);
        cut |= keep < n;
    }
    (out, cut)
}

impl Ops {
    pub fn command(&self, args: &[String]) -> Result<std::process::Command> {
        let mut c = std::process::Command::new(std::env::current_exe()?);
        c.env_remove("BOXVM_K8S").env_remove("BOXVM_HOST"); // the options below say where
        if let Some(k) = &self.cluster {
            c.args(k.cli_args());
        }
        c.args(args);
        Ok(c)
    }

    async fn run(&self, args: &[String], stdin: &[u8], limit: Duration) -> Result<Output> {
        let r = self.run_raw(args, stdin, limit, OUTPUT_CAP).await?;
        let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
        Ok(Output { stdout: text(r.stdout), stderr: text(r.stderr), code: r.code, truncated: r.truncated, timed_out: r.timed_out })
    }

    async fn run_raw(&self, args: &[String], stdin: &[u8], limit: Duration, cap: usize) -> Result<Raw> {
        let mut c = tokio::process::Command::from(self.command(args)?);
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = c.spawn()?;
        let mut input = child.stdin.take().unwrap();
        let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let work = async {
            let feed = async {
                let _ = input.write_all(stdin).await;
                drop(input);
            };
            let (_, (out, a), (err, b), status) = tokio::join!(feed, read_capped(out, cap), read_capped(err, OUTPUT_CAP), child.wait());
            anyhow::Ok(Raw {
                stdout: out,
                stderr: err,
                code: status?.code().unwrap_or(255),
                truncated: a || b,
                timed_out: false,
            })
        };
        match tokio::time::timeout(limit, work).await {
            Ok(r) => r,
            // Dropping the child kills the session, and the agent then kills the command.
            Err(_) => Ok(Raw {
                stdout: vec![], stderr: format!("timed out after {}s", limit.as_secs()).into_bytes(), code: 124, truncated: false, timed_out: true,
            }),
        }
    }

    async fn ok(&self, args: &[&str]) -> Result<String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        self.ok_owned(&args).await
    }

    async fn ok_owned(&self, args: &[String]) -> Result<String> {
        self.ok_with(args, b"").await
    }

    async fn ok_with(&self, args: &[String], stdin: &[u8]) -> Result<String> {
        let o = self.run(args, stdin, Duration::from_secs(600)).await?;
        if o.code != 0 {
            let e = o.stderr.trim();
            bail!("{}", e.strip_prefix("boxvm: ").unwrap_or(e));
        }
        Ok(o.stdout)
    }

    pub async fn list(&self) -> Result<Value> {
        serde_json::from_str(&self.ok(&["ls", "--json"]).await?).context("parsing sandbox list")
    }

    pub async fn create(&self, r: &CreateReq) -> Result<()> {
        crate::config::valid_name(&r.name)?;
        // `--flag=value` throughout, so that no value can turn into an option.
        let mut a = vec!["create".into(), r.name.clone(), if r.config.is_some() { "--config=-" } else { "--no-config" }.into()];
        let mut opt = |k: &str, v: &str| a.push(format!("--{k}={v}"));
        for (k, v) in [("profile", &r.profile), ("image", &r.image), ("memory", &r.memory), ("disk", &r.disk), ("user", &r.user), ("workdir", &r.workdir), ("net", &r.net), ("idle-timeout", &r.idle_timeout),
            ("clone", &r.clone), ("branch", &r.branch), ("clone-dir", &r.clone_dir)] {
            if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
                opt(k, v);
            }
        }
        if let Some(c) = r.cpus {
            opt("cpus", &c.to_string());
        }
        if let Some(d) = r.depth {
            opt("depth", &d.to_string());
        }
        for (k, l) in [("mount", &r.mounts), ("hide", &r.hide), ("protect", &r.protect), ("allow", &r.allow), ("deny", &r.deny), ("publish", &r.ports)] {
            for v in l {
                opt(k, v);
            }
        }
        for (k, v) in &r.env {
            opt("env", &format!("{k}={v}"));
        }
        self.ok_with(&a, r.config.as_deref().unwrap_or_default().as_bytes()).await?;
        Ok(())
    }

    pub async fn export(&self, name: &str) -> Result<String> {
        crate::config::valid_name(name)?;
        self.ok(&["export", name]).await
    }

    pub async fn start(&self, name: &str) -> Result<()> {
        crate::config::valid_name(name)?;
        self.ok(&["start", name]).await.map(drop)
    }

    pub async fn stop(&self, name: &str) -> Result<()> {
        crate::config::valid_name(name)?;
        self.ok(&["stop", name]).await.map(drop)
    }

    pub async fn remove(&self, name: &str) -> Result<()> {
        crate::config::valid_name(name)?;
        self.ok(&["rm", "--force", name]).await.map(drop)
    }

    /// `verb` is allow, deny, remove or default.
    pub async fn net(&self, name: &str, verb: &str, rules: &[String]) -> Result<()> {
        crate::config::valid_name(name)?;
        if !["allow", "deny", "remove", "default"].contains(&verb) {
            bail!("unknown action {verb:?}");
        }
        let mut a = vec!["net".to_string(), name.into(), verb.into(), "--".into()];
        a.extend(rules.iter().cloned());
        self.ok_owned(&a).await.map(drop)
    }

    pub async fn idle(&self, name: &str, time: &str) -> Result<()> {
        crate::config::valid_name(name)?;
        crate::config::parse_idle(time)?;
        self.ok(&["idle", name, time]).await.map(drop)
    }

    /// Applies when it starts the next time, or at once with `restart`.
    pub async fn resize(&self, name: &str, cpus: Option<u32>, memory: Option<&str>, restart: bool) -> Result<()> {
        crate::config::valid_name(name)?;
        let mut a = vec!["resize".to_string(), name.into()];
        a.extend(cpus.map(|n| format!("--cpus={n}")));
        a.extend(memory.map(|m| format!("--memory={m}")));
        a.extend(restart.then(|| "--restart".to_string()));
        self.ok_owned(&a).await.map(drop)
    }

    /// All that are running, or the one named.
    pub async fn stats(&self, name: Option<&str>) -> Result<Value> {
        let mut a = vec!["stats", "--json"];
        if let Some(n) = name {
            crate::config::valid_name(n)?;
            a.push(n);
        }
        serde_json::from_str(&self.ok(&a).await?).context("parsing the numbers")
    }

    pub async fn net_log(&self, name: &str, all: bool) -> Result<Vec<Value>> {
        crate::config::valid_name(name)?;
        let mut a = ["net", name, "log", "--json"].map(String::from).to_vec();
        if !all {
            a.push("--last=200".into());
        }
        let r = self.run_raw(&a, b"", Duration::from_secs(60), FILE_CAP).await?;
        let t = String::from_utf8_lossy(&r.stdout);
        if r.code != 0 {
            bail!("{}", String::from_utf8_lossy(&r.stderr).trim().trim_start_matches("boxvm: "));
        }
        Ok(t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
    }

    pub async fn exec(&self, name: &str, e: Exec) -> Result<Output> {
        crate::config::valid_name(name)?;
        let mut a = vec!["exec".to_string(), name.into()];
        a.extend(e.workdir.map(|w| format!("--workdir={w}")));
        a.extend(e.user.map(|u| format!("--user={u}")));
        a.extend(e.env.iter().map(|(k, v)| format!("--env={k}={v}")));
        a.push("--".into());
        a.extend(e.argv);
        self.run(&a, &e.stdin, e.timeout.unwrap_or(Duration::from_secs(120))).await
    }

    async fn file(&self, name: &str, path: &str, script: &str, stdin: &[u8]) -> Result<Vec<u8>> {
        crate::config::valid_name(name)?;
        if !path.starts_with('/') {
            bail!("path must be absolute");
        }
        let args = ["exec", name, "--workdir=/", "--", "sh", "-c", script, "sh", path].map(String::from);
        let r = self.run_raw(&args, stdin, Duration::from_secs(300), FILE_CAP).await?;
        if r.code != 0 {
            bail!("{}", String::from_utf8_lossy(&r.stderr).trim());
        }
        if r.truncated {
            bail!("{path} is larger than {} MiB", FILE_CAP >> 20);
        }
        Ok(r.stdout)
    }

    pub async fn read_file(&self, name: &str, path: &str) -> Result<Vec<u8>> {
        self.file(name, path, r#"cat < "$1""#, b"").await
    }

    pub async fn write_file(&self, name: &str, path: &str, data: &[u8]) -> Result<()> {
        self.file(name, path, r#"mkdir -p "$(dirname "$1")" && cat > "$1""#, data).await.map(drop)
    }
}
