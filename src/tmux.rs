//! `boxvm tmux`: shells of several sandboxes side by side, in the tmux of this machine.

use crate::{sandboxes, Backend};
use anyhow::{bail, ensure, Context, Result};
use std::process::{Command, Stdio};

fn tmux(args: &[&str]) -> Result<String> {
    let o = Command::new("tmux").args(args).stdin(Stdio::null()).output().context("running tmux; is it installed?")?;
    ensure!(o.status.success(), "tmux: {}", String::from_utf8_lossy(&o.stderr).trim());
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// The same sandboxes at the same place give the same name. tmux does not take `.` and `:`.
fn session_name(place: &str, names: &[String]) -> String {
    let place: String = place.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    format!("boxvm{}{place}/{}", if place.is_empty() { "" } else { "-" }, names.join("+"))
}

/// What a pane runs. The tmux server may be older than this command and have
/// another environment, so everything that matters is in the arguments.
fn pane(be: &Backend, name: &str) -> Result<Vec<String>> {
    let mut a: Vec<String> = ["env", "-u", "BOXVM_K8S", "-u", "BOXVM_HOST"].map(String::from).to_vec();
    a.extend(crate::code::ENVIRONMENT.iter().filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}"))));
    a.push(std::env::current_exe()?.to_str().context("path is not UTF-8")?.into());
    if let Some(p) = &be.0 {
        a.extend(p.pinned()?.0);
    }
    a.extend(["shell".into(), name.into()]);
    Ok(a)
}

pub fn main(be: &Backend, mut names: Vec<String>) -> Result<i32> {
    if names.is_empty() {
        names = sandboxes(be)?.into_iter().filter(|(_, st)| st == "running").map(|(s, _)| s.name).collect();
        ensure!(!names.is_empty(), "no sandbox is running; name those to open: boxvm tmux NAME NAME");
    }
    let mut seen = std::collections::HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names.iter().try_for_each(|n| crate::config::valid_name(n))?;
    let place = be.0.as_ref().map(|p| p.pinned()).transpose()?.map_or(String::new(), |p| p.1);
    let session = session_name(&place, &names);
    // tmux in tmux is confusing, so there it becomes a window.
    let inside = std::env::var_os("TMUX").is_some_and(|t| !t.is_empty());
    let exact = format!("={session}");
    if inside || tmux(&["has-session", "-t", &exact]).is_err() {
        // First, because a pane whose command fails is gone before anyone can read why.
        names.iter().try_for_each(|n| be.start(n))?;
        let first = if inside {
            vec!["new-window", "-n", "boxvm"]
        } else {
            vec!["new-session", "-d", "-x", "200", "-y", "50", "-s", &session]
        };
        let mut window = String::new();
        for (i, n) in names.iter().enumerate() {
            let mut a = if i == 0 { first.clone() } else { vec!["split-window", "-t", &window] };
            let command = pane(be, n)?;
            a.extend(["-P", "-F", "#{pane_id}", "--"]);
            a.extend(command.iter().map(String::as_str));
            let r = tmux(&a).and_then(|id| {
                if i == 0 {
                    window = id.clone();
                    tmux(&["set-option", "-w", "-t", &id, "pane-border-status", "top"])?;
                    // Not the title of the pane, which the sandbox can change.
                    tmux(&["set-option", "-w", "-t", &id, "pane-border-format", " #{@boxvm} "])?;
                }
                tmux(&["set-option", "-p", "-t", &id, "@boxvm", n])?;
                tmux(&["select-layout", "-t", &id, "tiled"]) // makes room for the next one
            });
            if let Err(e) = r {
                if !window.is_empty() {
                    let _ = tmux(&["kill-window", "-t", &window]);
                }
                bail!("opening {n}: {e:#}");
            }
        }
        tmux(&["select-pane", "-t", &window])?;
        if inside {
            return Ok(0);
        }
        tmux(&["set-option", "-t", &exact, "mouse", "on"])?;
    }
    Ok(Command::new("tmux").args(["attach-session", "-t", &exact]).status()?.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    #[test]
    fn session_names() {
        let n = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::session_name("", &n(&["a", "b-c"])), "boxvm/a+b-c");
        assert_eq!(super::session_name("big.host.boxvm", &n(&["a"])), "boxvm-big-host-boxvm/a");
        assert_ne!(super::session_name("", &n(&["a", "b-c"])), super::session_name("", &n(&["a-b", "c"])));
    }
}
