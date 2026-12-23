//! Network presets of your own: `~/.config/boxvm/presets.toml`.
//!
//! They are replaced by their hosts when a rule is added, on the machine where
//! you type the command. The daemon, which may run on a remote machine or in a
//! cluster, only ever sees hosts and built-in presets.

use crate::policy::{Policy, PRESETS};
use anyhow::{bail, ensure, Context, Result};
use std::collections::BTreeMap;
use std::fs;

type Own = BTreeMap<String, Vec<String>>;

fn builtin(rule: &str) -> bool {
    PRESETS.iter().any(|p| p.0 == rule)
}

fn parse(text: &str) -> Result<Own> {
    let own: Own = toml::from_str(text)?;
    for name in own.keys() {
        crate::config::valid_name(name)?;
        ensure!(!builtin(&format!("@{name}")), "@{name} is built in; choose another name. Yours can include it: [\"@{name}\", ...]");
    }
    for name in own.keys() {
        let rules = resolve(&own, &[format!("@{name}")], 0)?;
        Policy { allow: rules, ..Default::default() }.compile().with_context(|| format!("in @{name}"))?;
    }
    Ok(own)
}

fn load() -> Result<Own> {
    let p = crate::profile::config_dir()?.join("presets.toml");
    match fs::read_to_string(&p) {
        Ok(t) => parse(&t).with_context(|| format!("in {}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Own::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", p.display())),
    }
}

fn resolve(own: &Own, rules: &[String], depth: u8) -> Result<Vec<String>> {
    ensure!(depth < 8, "preset {} includes itself", rules.join(" "));
    let mut out: Vec<String> = vec![];
    for r in rules {
        let found = match r.strip_prefix('@') {
            Some(n) if !builtin(r) => match own.get(n) {
                Some(hosts) => resolve(own, hosts, depth + 1)?,
                None => {
                    let known: Vec<_> = PRESETS.iter().map(|p| p.0.to_string()).chain(own.keys().map(|n| format!("@{n}"))).collect();
                    bail!("unknown preset {r}; known presets: {}. Add your own in ~/.config/boxvm/presets.toml", known.join(" "));
                }
            },
            _ => vec![r.clone()],
        };
        for f in found {
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    Ok(out)
}

/// Replace your own presets by what they contain. Built-in ones stay as they are.
pub fn expand(rules: &[String]) -> Result<Vec<String>> {
    // A mistake in the file must not get in the way of rules that do not need it.
    let own = if rules.iter().any(|r| r.starts_with('@') && !builtin(r)) { load()? } else { Own::new() };
    resolve(&own, rules, 0)
}

/// Every preset with its rules, built-in ones first.
pub fn all() -> Result<Vec<(String, Vec<String>)>> {
    let b = PRESETS.iter().map(|(n, h)| (n.to_string(), h.iter().map(|h| h.to_string()).collect()));
    Ok(b.chain(load()?.into_iter().map(|(n, h)| (format!("@{n}"), h))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(text: &str, rule: &str) -> Result<Vec<String>> {
        resolve(&parse(text)?, &[rule.into()], 0)
    }

    #[test]
    fn own_presets() {
        let t = "work = [\"git.example.com:443\", \"10.0.0.0/8\", \"@pypi\"]\nall = [\"@work\", \"@npm\", \"@pypi\"]";
        assert_eq!(get(t, "@work").unwrap(), ["git.example.com:443", "10.0.0.0/8", "@pypi"]);
        assert_eq!(get(t, "@all").unwrap(), ["git.example.com:443", "10.0.0.0/8", "@pypi", "@npm"]);
        assert_eq!(get(t, "x.com").unwrap(), ["x.com"]);
        assert!(get(t, "@nope").unwrap_err().to_string().contains("@work"));
    }

    #[test]
    fn mistakes_are_refused() {
        for t in ["github = [\"evil.com\"]", "a = [\"@b\"]\nb = [\"@a\"]", "a = [\"@nope\"]", "a = [\"x y\"]", "\"@a\" = []", "a = \"x.com\""] {
            assert!(parse(t).is_err(), "{t}");
        }
    }
}
