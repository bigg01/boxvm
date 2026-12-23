//! MCP server on stdio, so that coding agents can use sandboxes.
//!
//! The agent is not trusted either: it may have read a malicious web page. It
//! only gets sandboxes it made, directories and hosts the user approved up
//! front, and no way to widen those itself.

use crate::ops::{CreateReq, Exec, Ops, Output};
use anyhow::{bail, Context, Result};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

const PREFIX: &str = "agent-";
const SHOWN: usize = 40_000;
const DEFAULT_ALLOW: &[&str] = &["@npm", "@pypi", "@crates", "@go", "@debian", "@ubuntu", "@alpine", "@github"];

pub struct Limits {
    pub roots: Vec<PathBuf>,
    pub allow: Vec<String>,
    pub sandboxes: Vec<String>,
}

impl Limits {
    pub fn new(roots: Vec<PathBuf>, allow: Vec<String>, sandboxes: Vec<String>) -> Result<Limits> {
        let mut r = vec![];
        if roots.is_empty() {
            // The agent's project, unless it was started somewhere far too broad.
            let cwd = std::env::current_dir()?.canonicalize()?;
            let home = std::env::var_os("HOME").and_then(|h| PathBuf::from(h).canonicalize().ok());
            if !home.is_some_and(|h| h.starts_with(&cwd)) && cwd.parent().is_some() {
                r.push(cwd);
            }
        }
        for p in roots {
            r.push(p.canonicalize().with_context(|| format!("resolving {}", p.display()))?);
        }
        let allow = if allow.is_empty() { DEFAULT_ALLOW.iter().map(|s| s.to_string()).collect() } else { allow };
        crate::policy::Policy { allow: crate::preset::expand(&allow)?, ..Default::default() }.compile()?;
        Ok(Limits { roots: r, allow, sandboxes })
    }

    fn check_name(&self, n: &str) -> Result<()> {
        if !n.starts_with(PREFIX) && !self.sandboxes.iter().any(|s| s == n) {
            bail!("no access to sandbox {n:?}; the user can grant it with `boxvm mcp --sandbox {n}`");
        }
        Ok(())
    }

    fn check_rule(&self, r: &str) -> Result<()> {
        if !self.allow.iter().any(|a| a == r || a == "*") {
            bail!("network rule {r:?} is not pre-approved. Approved: {}. Ask the user to run `boxvm net SANDBOX allow {r}` after the sandbox exists.", self.allow.join(" "));
        }
        Ok(())
    }

    fn mount(&self, m: &MountArg) -> Result<(String, Vec<String>)> {
        let p = PathBuf::from(&m.path);
        let p = p.canonicalize().with_context(|| format!("resolving {}", m.path))?;
        if !self.roots.iter().any(|r| p.starts_with(r)) {
            let roots: Vec<_> = self.roots.iter().map(|r| r.display().to_string()).collect();
            bail!("{} is outside the approved directories [{}]; the user can add it with `boxvm mcp --allow-mount DIR`", p.display(), roots.join(", "));
        }
        let s = p.to_str().context("path is not UTF-8")?;
        if s.contains(':') {
            bail!("paths containing ':' cannot be mounted");
        }
        // Git runs these on the host, so a sandbox must not be able to edit them.
        let protect = [".git/hooks", ".git/config"].iter().map(|g| p.join(g)).filter(|g| !m.read_only && g.exists())
            .map(|g| g.display().to_string()).collect();
        Ok((format!("{s}:{s}{}", if m.read_only { ":ro" } else { "" }), protect))
    }
}

#[derive(Deserialize)]
struct MountArg {
    path: String,
    #[serde(default)]
    read_only: bool,
}

#[derive(Deserialize)]
struct CreateArg {
    name: Option<String>,
    image: Option<String>,
    cpus: Option<u32>,
    memory: Option<String>,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    mounts: Vec<MountArg>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct ExecArg {
    sandbox: String,
    command: String,
    workdir: Option<String>,
    #[serde(default)]
    stdin: String,
    timeout_seconds: Option<u64>,
}

#[derive(Deserialize)]
struct FileArg {
    sandbox: String,
    path: String,
    #[serde(default)]
    content: String,
}

#[derive(Deserialize)]
struct NameArg {
    sandbox: String,
}

fn tools(l: &Limits) -> Value {
    let s = |d: &str| json!({"type": "string", "description": d});
    let tool = |name: &str, desc: String, props: Value, req: &[&str], hint: Value| json!({
        "name": name, "description": desc, "annotations": hint,
        "inputSchema": {"type": "object", "properties": props, "required": req, "additionalProperties": false},
    });
    let roots: Vec<_> = l.roots.iter().map(|r| r.display().to_string()).collect();
    let sandbox = s("Sandbox name, as returned by sandbox_create");
    let read = json!({"readOnlyHint": true});
    let write = json!({"readOnlyHint": false, "destructiveHint": false});
    json!([
        tool("sandbox_create", format!(
            "Create and start an isolated microVM with its own Linux kernel. Use it to run untrusted code, install packages or try risky commands. \
             It has root, no access to host files beyond `mounts`, and no network beyond `allow`. It persists until deleted. \
             Approved network rules: {}. Approved mount directories: {}.", l.allow.join(" "), if roots.is_empty() { "none".into() } else { roots.join(", ") }),
            json!({
                "name": s("Optional name; gets the prefix agent-"),
                "image": s("Container image for the root filesystem, e.g. python:3.13, node:24 or rust:1. Default: Debian with git and curl"),
                "cpus": {"type": "integer", "minimum": 1},
                "memory": s("Memory limit such as 2G"),
                "allow": {"type": "array", "items": {"type": "string"}, "description": "Network rules, from the approved list. Default: no network"},
                "mounts": {"type": "array", "description": "Host directories to share, at the same path. Writable unless read_only", "items": {
                    "type": "object", "properties": {"path": s("Absolute host directory"), "read_only": {"type": "boolean"}}, "required": ["path"], "additionalProperties": false}},
                "env": {"type": "object", "additionalProperties": {"type": "string"}},
            }), &[], write.clone()),
        tool("sandbox_exec", "Run a shell command (sh -c) in a sandbox and return its output and exit code. Starts the sandbox if it is stopped.".into(),
            json!({"sandbox": sandbox, "command": s("Shell command"), "workdir": s("Working directory. Default: the first mount, or the image's"),
                "stdin": s("Text to send to standard input"), "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 3600, "description": "Default 120"}}),
            &["sandbox", "command"], json!({"readOnlyHint": false, "openWorldHint": true})),
        tool("sandbox_write_file", "Write a text file in a sandbox, creating parent directories.".into(),
            json!({"sandbox": sandbox, "path": s("Absolute path"), "content": s("File content")}), &["sandbox", "path", "content"], write),
        tool("sandbox_read_file", "Read a text file from a sandbox.".into(), json!({"sandbox": sandbox, "path": s("Absolute path")}), &["sandbox", "path"], read.clone()),
        tool("sandbox_list", "List the sandboxes you can use.".into(), json!({}), &[], read.clone()),
        tool("sandbox_network_log", "Show recent connection attempts and why any were denied. Check this when a download fails.".into(), json!({"sandbox": sandbox}), &["sandbox"], read),
        tool("sandbox_delete", "Stop a sandbox and delete it with its disk.".into(), json!({"sandbox": sandbox}), &["sandbox"], json!({"readOnlyHint": false, "destructiveHint": true})),
    ])
}

fn clip(s: &str) -> String {
    if s.len() <= SHOWN {
        return s.to_string();
    }
    // Errors tend to be at the end, so keep both ends.
    let head = s.floor_char_boundary(SHOWN / 2);
    let tail = s.ceil_char_boundary(s.len() - SHOWN / 2);
    format!("{}\n[... {} bytes omitted ...]\n{}", &s[..head], tail - head, &s[tail..])
}

fn describe(o: &Output) -> String {
    let mut t = format!("exit code: {}\n", o.code);
    for (name, s) in [("stdout", &o.stdout), ("stderr", &o.stderr)] {
        if !s.is_empty() {
            t += &format!("--- {name} ---\n{}\n", clip(s));
        }
    }
    if o.truncated {
        t += "[output exceeded 1 MiB and was cut]\n";
    }
    t
}

struct Server {
    ops: Ops,
    limits: Limits,
}

impl Server {
    async fn call(&self, tool: &str, args: Value) -> Result<String> {
        fn parse<T: DeserializeOwned>(v: Value) -> Result<T> {
            serde_json::from_value(v).context("invalid arguments")
        }
        match tool {
            "sandbox_create" => {
                let a: CreateArg = parse(args)?;
                let base = a.name.unwrap_or_else(|| format!("{:x}", std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis())));
                let name = format!("{PREFIX}{}", base.strip_prefix(PREFIX).unwrap_or(&base));
                let mut req = CreateReq { name: name.clone(), image: a.image, cpus: a.cpus, memory: a.memory, env: a.env, ..Default::default() };
                for r in a.allow {
                    self.limits.check_rule(&r)?;
                    req.allow.push(r);
                }
                for m in &a.mounts {
                    let (m, protect) = self.limits.mount(m)?;
                    req.mounts.push(m);
                    req.protect.extend(protect);
                }
                self.ops.create(&req).await?;
                if let Err(e) = self.ops.start(&name).await {
                    let _ = self.ops.remove(&name).await;
                    return Err(e);
                }
                Ok(format!("Created and started sandbox {name}. Network: {}.", if req.allow.is_empty() { "none".into() } else { req.allow.join(" ") }))
            }
            "sandbox_exec" => {
                let a: ExecArg = parse(args)?;
                self.limits.check_name(&a.sandbox)?;
                let timeout = Some(Duration::from_secs(a.timeout_seconds.unwrap_or(120).clamp(1, 3600)));
                let argv = vec!["sh".into(), "-c".into(), a.command];
                let o = self.ops.exec(&a.sandbox, Exec { argv, workdir: a.workdir, stdin: a.stdin.into_bytes(), timeout, ..Default::default() }).await?;
                Ok(describe(&o))
            }
            "sandbox_write_file" | "sandbox_read_file" => {
                let a: FileArg = parse(args)?;
                self.limits.check_name(&a.sandbox)?;
                if tool == "sandbox_write_file" {
                    self.ops.write_file(&a.sandbox, &a.path, a.content.as_bytes()).await?;
                    return Ok(format!("wrote {} bytes to {}", a.content.len(), a.path));
                }
                Ok(clip(&String::from_utf8_lossy(&self.ops.read_file(&a.sandbox, &a.path).await?)))
            }
            "sandbox_list" => {
                let all = self.ops.list().await?;
                let mine: Vec<_> = all.as_array().into_iter().flatten()
                    .filter(|s| s["name"].as_str().is_some_and(|n| self.limits.check_name(n).is_ok())).collect();
                Ok(serde_json::to_string_pretty(&mine)?)
            }
            "sandbox_network_log" => {
                let a: NameArg = parse(args)?;
                self.limits.check_name(&a.sandbox)?;
                let log = self.ops.net_log(&a.sandbox, false).await?;
                let lines: Vec<_> = log.iter().map(|l| l.to_string()).collect();
                Ok(if lines.is_empty() { "no connection attempts".into() } else { clip(&lines.join("\n")) })
            }
            "sandbox_delete" => {
                let a: NameArg = parse(args)?;
                self.limits.check_name(&a.sandbox)?;
                self.ops.remove(&a.sandbox).await?;
                Ok(format!("deleted {}", a.sandbox))
            }
            _ => bail!("unknown tool {tool:?}"),
        }
    }

    async fn handle(&self, m: &Value) -> Option<Value> {
        let id = m.get("id").filter(|i| !i.is_null())?.clone(); // notifications get no reply
        let method = m["method"].as_str()?; // nor do responses
        let result = match method {
            "initialize" => json!({
                "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "boxvm", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Isolated microVM sandboxes. Prefer them for untrusted code, unfamiliar packages and destructive experiments. Delete sandboxes you no longer need.",
            }),
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools(&self.limits)}),
            "tools/call" => {
                let args = m["params"].get("arguments").cloned().unwrap_or(json!({}));
                let (text, err) = match self.call(m["params"]["name"].as_str().unwrap_or(""), args).await {
                    Ok(t) => (t, false),
                    Err(e) => (format!("{e:#}"), true),
                };
                json!({"content": [{"type": "text", "text": text}], "isError": err})
            }
            _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("unknown method {method}")}})),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }
}

pub fn main(ops: Ops, limits: Limits) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let srv = Arc::new(Server { ops, limits });
        let out = Arc::new(Mutex::new(tokio::io::stdout()));
        let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
        let mut calls = tokio::task::JoinSet::new();
        while let Some(line) = lines.next_line().await? {
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            let (srv, out) = (srv.clone(), out.clone());
            calls.spawn(async move {
                if let Some(r) = srv.handle(&m).await {
                    let mut o = out.lock().await;
                    let _ = o.write_all(format!("{r}\n").as_bytes()).await;
                    let _ = o.flush().await;
                }
            });
        }
        while calls.join_next().await.is_some() {}
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits() {
        let l = Limits::new(vec!["/usr/share".into()], vec![], vec!["mine".into()]).unwrap();
        assert!(l.check_name("agent-x").is_ok() && l.check_name("mine").is_ok() && l.check_name("other").is_err());
        assert!(l.check_rule("@pypi").is_ok() && l.check_rule("evil.com").is_err() && l.check_rule("*").is_err());
        let m = |p: &str| l.mount(&MountArg { path: p.into(), read_only: true });
        assert_eq!(m("/usr/share").unwrap().0, "/usr/share:/usr/share:ro");
        assert!(m("/usr/share/../bin").is_err());
        assert!(m("/").is_err());
        assert!(Limits::new(vec!["/usr".into()], vec!["*".into()], vec![]).unwrap().check_rule("x.com").is_ok());
    }

    #[test]
    fn clipping_keeps_both_ends() {
        let s = format!("start{}end", "é".repeat(SHOWN));
        let c = clip(&s);
        assert!(c.len() < SHOWN + 100 && c.starts_with("start") && c.ends_with("end"));
    }
}
