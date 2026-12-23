//! `boxvm claude`: Claude Code on the current directory, but in a sandbox.

use crate::code::{launch, name_for, note, open_existing, share};
use crate::config::FileConfig;
use crate::{client, defer_signals, Backend, Create, ExecArgs};
use anyhow::{Context, Result};

/// How Claude Code can be signed in without a login in the sandbox.
const KEYS: [&str; 2] = ["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"];

pub fn main(be: &Backend, name: Option<String>, mut opts: Create, args: Vec<String>) -> Result<i32> {
    let cwd = std::env::current_dir()?.canonicalize()?;
    let base = cwd.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let derived = name.is_none();
    let name = name.unwrap_or_else(|| name_for(&format!("claude-{base}")));
    crate::config::valid_name(&name)?;
    if !open_existing(be, &name, &cwd, derived, &opts, "boxvm claude --name")? {
        // Files of the project do not choose what Claude may do; options can.
        let mut f = FileConfig { workdir: Some(cwd.to_str().context("the directory name is not UTF-8")?.into()), ..Default::default() };
        if opts.config.is_none() {
            opts.no_config = true;
            opts.profile.get_or_insert_with(|| "claude".into());
            share(&cwd, None, &mut f)?;
        }
        let file = opts.config.is_none().then(|| (f, cwd.clone()));
        defer_signals(|| launch(be, &name, opts, file))?;
    }
    be.start(&name)?;
    // Only for this session, so never stored. Elsewhere it would show up in a process list.
    let env = if be.0.is_none() { KEYS.iter().filter_map(|k| Some((k.to_string(), std::env::var(k).ok()?))).collect() } else { vec![] };
    let mut command = vec!["claude".to_string()];
    let plugins = be.load(&name)?.mcp;
    if !plugins.is_empty() {
        command.push(format!("--mcp-config={}", crate::gateway::client_config(&plugins)));
    }
    command.extend(args);
    let tty = client::interactive();
    let code = be.exec(&name, tty, ExecArgs { command, env, ..Default::default() })?;
    if tty {
        note(format!("{name} stops when it is idle; to stop it now: boxvm{} stop {name}", be.0.as_ref().map(|p| p.flag()).unwrap_or_default()));
    }
    Ok(code)
}
