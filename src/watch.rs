//! Warnings about unusual behavior of a sandbox. The daemon decides, from what it
//! measures on the host, so a hostile guest can neither fake nor hide them.
//! They are hints: a patient attacker stays below every limit.

use crate::config::{sandbox_dir, Sandbox};
use crate::place::Place;
use crate::{daemon, Backend};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::time::{Duration, Instant};

const MINUTE: Duration = Duration::from_secs(60);
/// Usage is judged over this time, and the same warning comes once in it.
const WINDOW: Duration = Duration::from_secs(600);
const REFUSED: usize = 20;
const PRIVATE: usize = 3;
const TOOLS: usize = 5;
const SENT: u64 = 200 << 20;
const CPU: f64 = 90.0;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Alert {
    #[serde(default)]
    pub sandbox: String,
    #[serde(default)]
    pub time: String,
    pub kind: String,
    /// Unlikely in ordinary work; can stop the sandbox.
    pub serious: bool,
    pub message: String,
}

#[derive(Default)]
pub struct Watch {
    refused: VecDeque<Instant>,
    /// Different private addresses.
    private: VecDeque<(Instant, String)>,
    tools: VecDeque<Instant>,
    /// CPU percent, and bytes sent since the start.
    usage: VecDeque<(Instant, f64, u64)>,
    last: HashMap<&'static str, Instant>,
}

impl Watch {
    fn alert(&mut self, now: Instant, kind: &'static str, serious: bool, message: String) -> Option<Alert> {
        if self.last.get(kind).is_some_and(|t| now - *t < WINDOW) {
            return None;
        }
        self.last.insert(kind, now);
        Some(Alert { sandbox: String::new(), time: String::new(), kind: kind.into(), serious, message })
    }

    /// A refused connection; `private` if it was meant for this machine or its network.
    pub fn refused(&mut self, now: Instant, host: &str, private: bool) -> Option<Alert> {
        let host = host.escape_debug().to_string();
        if private {
            self.private.retain(|(t, h)| now - *t < MINUTE && *h != host);
            self.private.push_back((now, host.clone()));
            self.private.truncate(100);
            if self.private.len() >= PRIVATE {
                let list: Vec<_> = self.private.iter().take(5).map(|(_, h)| h.as_str()).collect();
                let m = format!("tried to reach several addresses of your private network: {}", list.join(", "));
                if let Some(a) = self.alert(now, "private-network", true, m) {
                    return Some(a);
                }
            }
        }
        if count(&mut self.refused, now) >= REFUSED {
            return self.alert(now, "refused-connections", true, format!("{REFUSED} connections refused within a minute, the last one to {host}"));
        }
        None
    }

    pub fn disguised(&mut self, now: Instant, host: &str, reason: &str) -> Option<Alert> {
        self.alert(now, "disguised-connection", true, format!("a connection to {} was meant for another server: {}", host.escape_debug(), reason.escape_debug()))
    }

    pub fn refused_tool(&mut self, now: Instant, plugin: &str, tool: &str) -> Option<Alert> {
        if count(&mut self.tools, now) < TOOLS {
            return None;
        }
        self.alert(now, "refused-tools", true, format!("{TOOLS} plugin calls refused within a minute, the last one {} {}", plugin.escape_debug(), tool.escape_debug()))
    }

    /// Called every few seconds. Both can be ordinary work, such as a build or a push.
    pub fn usage(&mut self, now: Instant, cpu: f64, sent: u64) -> Vec<Alert> {
        self.usage.push_back((now, cpu, sent));
        while self.usage.front().is_some_and(|u| now - u.0 > WINDOW) {
            self.usage.pop_front();
        }
        let (from, _, before) = self.usage[0];
        let mut v = vec![];
        if sent - before > SENT {
            v.extend(self.alert(now, "upload", false, format!("sent {} MiB within ten minutes", (sent - before) >> 20)));
        }
        let mean = self.usage.iter().map(|u| u.1).sum::<f64>() / self.usage.len() as f64;
        // A little less, because the samples do not fall on the edges.
        if now - from >= WINDOW - Duration::from_secs(15) && mean >= CPU {
            v.extend(self.alert(now, "cpu", false, format!("used {mean:.0}% of its CPUs for ten minutes")));
        }
        v
    }
}

/// How many there were in the last minute, with this one.
fn count(q: &mut VecDeque<Instant>, now: Instant) -> usize {
    q.push_back(now);
    while q.front().is_some_and(|t| now - *t >= MINUTE) || q.len() > 1000 {
        q.pop_front();
    }
    q.len()
}

fn load(name: &str) -> Result<Vec<Alert>> {
    let dir = sandbox_dir(name)?;
    let text = ["alerts.log.old", "alerts.log"].map(|f| fs::read_to_string(dir.join(f)).unwrap_or_default()).concat();
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).map(|a| Alert { sandbox: name.into(), ..a }).collect())
}

#[derive(clap::Args)]
pub struct Args {
    /// [default: all sandboxes]
    name: Option<String>,
    /// Go on and show new ones
    #[arg(short, long, conflicts_with = "json")]
    follow: bool,
    #[arg(long)]
    json: bool,
    /// Whether a serious warning stops the sandbox. Applies at once
    #[arg(long, value_name = "WHEN", value_parser = ["on", "off"], requires = "name")]
    stop: Option<String>,
    /// Forget the warnings of this sandbox
    #[arg(long, requires = "name", conflicts_with_all = ["follow", "json", "stop"])]
    clear: bool,
}

fn show(a: &Alert) {
    println!("{} {:<20} {:<8} {}", a.time, a.sandbox, if a.serious { "serious" } else { "note" }, a.message);
}

pub fn main(be: &Backend, a: Args) -> Result<i32> {
    if let (Some(name), Some(w)) = (&a.name, &a.stop) {
        let on = w == "on";
        be.edit(name, &["watch".into(), name.clone(), format!("--stop={w}")], |sb| {
            sb.stop_on_alert = on;
            Ok(())
        })?;
        return Ok(0);
    }
    let mut args = vec!["watch".to_string()];
    args.extend(a.name.clone());
    args.extend([(a.follow, "--follow"), (a.json, "--json"), (a.clear, "--clear")].iter().filter(|f| f.0).map(|f| f.1.to_string()));
    match (&be.0, &a.name) {
        (Some(p @ Place::Host(_)), n) => return p.exec_wait(n.as_deref().unwrap_or(""), false, &args),
        (Some(p), Some(n)) => {
            be.load(n)?;
            return p.exec_wait(n, false, &args);
        }
        // Each pod knows only its own.
        (Some(p), None) => {
            ensure!(!a.follow, "on Kubernetes, name the sandbox to follow");
            let on: Vec<String> = p.list()?.into_iter().filter(|(_, st)| st == "running").map(|(s, _)| s.name).collect();
            let ask = |n: &String| -> Result<Vec<Alert>> { Ok(serde_json::from_str(&p.output(n, &["watch".into(), n.clone(), "--json".into()])?)?) };
            let got: Vec<_> = std::thread::scope(|t| on.iter().map(|n| t.spawn(|| ask(n))).collect::<Vec<_>>().into_iter().map(|h| h.join().unwrap()).collect());
            // One may just have stopped.
            return print(got.into_iter().filter_map(Result::ok).flatten().collect(), a.json);
        }
        (None, _) => {}
    }
    if let Some(n) = &a.name {
        Sandbox::load(n)?;
        if a.clear {
            for f in ["alerts.log.old", "alerts.log"] {
                match fs::remove_file(sandbox_dir(n)?.join(f)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => bail!("{e}"),
                    _ => {}
                }
            }
            return Ok(0);
        }
    }
    let all = || -> Result<Vec<Alert>> {
        let names = match &a.name {
            Some(n) => vec![n.clone()],
            None => crate::sandboxes(be)?.into_iter().map(|(s, _)| s.name).collect(),
        };
        Ok(names.iter().filter_map(|n| load(n).ok()).flatten().collect())
    };
    let mut seen = all()?;
    print(seen.clone(), a.json)?;
    if !a.follow {
        return Ok(0);
    }
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = all()?;
        now.iter().filter(|x| !seen.contains(x)).for_each(show);
        seen = now;
    }
}

fn print(mut all: Vec<Alert>, json: bool) -> Result<i32> {
    all.sort_by(|a, b| a.time.cmp(&b.time));
    match json {
        true => println!("{}", serde_json::to_string(&all)?),
        false => all.iter().for_each(show),
    }
    Ok(0)
}

/// Called by the daemon. Returns why the sandbox has to stop, if it has to.
pub fn record(name: &str, mut a: Alert) -> Result<Option<String>> {
    a.time = daemon::humantime();
    let line = format!("{}\n", serde_json::to_string(&a)?);
    daemon::CappedLog::open(sandbox_dir(name)?.join("alerts.log"), 1 << 20).context("writing the warning")?.write(line.as_bytes());
    let stop = a.serious && Sandbox::load(name)?.stop_on_alert;
    Ok(stop.then(|| format!("{name} was stopped after a warning: {}. To see all: boxvm watch {name}", a.message)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_but_not_single_refusals() {
        let (mut w, t) = (Watch::default(), Instant::now());
        let at = |s: u64| t + Duration::from_secs(s);
        assert!((0..100).all(|i| w.refused(at(i * 10), "a.com", false).is_none()), "one every ten seconds");
        let n = (0..60).filter_map(|_| w.refused(at(2000), "a.com", false)).count();
        assert_eq!(n, 1, "once, not for each");
        assert!((0..60).any(|_| w.refused(at(2700), "a.com", false).is_some()), "again later");
    }

    #[test]
    fn private_addresses_tools_and_disguise() {
        let (mut w, t) = (Watch::default(), Instant::now());
        assert!((0..10).all(|_| w.refused(t, "10.0.0.1", true).is_none()), "always the same one");
        assert!(w.refused(t, "10.0.0.2", true).is_none());
        let a = w.refused(t, "evil\u{1b}[2J", true).unwrap();
        assert!(a.serious && a.kind == "private-network" && a.message.contains("10.0.0.1") && !a.message.contains('\u{1b}'));
        assert_eq!((0..9).filter_map(|_| w.refused_tool(t, "p", "x")).count(), 1);
        assert!(w.disguised(t, "a.com", "r").is_some() && w.disguised(t, "a.com", "r").is_none());
    }

    #[test]
    fn uploads_and_cpu() {
        let (mut w, t) = (Watch::default(), Instant::now());
        let mut run = |from: u64, n: u64, cpu: f64, rate: u64| -> Vec<String> {
            (from..from + n).flat_map(|i| w.usage(t + Duration::from_secs(i * 5), cpu, i * rate)).map(|a| a.kind).collect()
        };
        assert!(run(0, 200, 50.0, 1 << 20).is_empty(), "120 MiB in ten minutes");
        assert!(run(200, 90, 100.0, 1 << 20).is_empty(), "87% on average");
        assert_eq!(run(290, 100, 100.0, 1 << 20), ["cpu"]);
        let mut w = Watch::default();
        w.usage(t, 1.0, 0);
        assert_eq!(w.usage(t + Duration::from_secs(5), 1.0, 300 << 20)[0].kind, "upload");
    }
}
