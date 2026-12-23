//! Network policy. Evaluated only on the host; the guest merely asks.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The guest's name for the host's loopback interface.
pub const HOST_ALIAS: &str = "host.internal";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Allow,
    #[default]
    Deny,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub default: Action,
    pub allow: Vec<String>,
    pub deny: Vec<String>,
}

pub const PRESETS: &[(&str, &[&str])] = &[
    ("@github", &["github.com", "*.github.com", "*.githubusercontent.com", "ghcr.io"]),
    ("@npm", &["registry.npmjs.org", "registry.yarnpkg.com"]),
    ("@pypi", &["pypi.org", "files.pythonhosted.org"]),
    ("@maven", &["repo.maven.apache.org", "repo1.maven.org", "plugins.gradle.org", "plugins-artifacts.gradle.org", "services.gradle.org"]),
    ("@crates", &["crates.io", "index.crates.io", "static.crates.io", "static.rust-lang.org"]),
    ("@go", &["proxy.golang.org", "sum.golang.org", "go.dev", "dl.google.com"]),
    ("@debian", &["deb.debian.org", "security.debian.org"]),
    ("@ubuntu", &["archive.ubuntu.com", "security.ubuntu.com", "ports.ubuntu.com"]),
    ("@alpine", &["dl-cdn.alpinelinux.org"]),
    ("@docker", &["docker.io", "*.docker.io", "*.docker.com", "*.cloudflarestorage.com"]),
    ("@vscode", &["marketplace.visualstudio.com", "*.gallery.vsassets.io", "*.gallerycdn.vsassets.io", "update.code.visualstudio.com", "vscode.download.prss.microsoft.com"]),
    ("@jetbrains", &["download.jetbrains.com", "download-cdn.jetbrains.com", "data.services.jetbrains.com", "plugins.jetbrains.com", "downloads.marketplace.jetbrains.com"]),
    ("@open-vsx", &["open-vsx.org", "openvsx.eclipsecontent.org"]),
    ("@anthropic", &["api.anthropic.com", "claude.ai", "claude.com", "platform.claude.com", "downloads.claude.ai"]),
    ("@openai", &["api.openai.com", "auth.openai.com", "chatgpt.com"]),
    ("@aws", &["*.amazonaws.com", "*.api.aws", "*.aws.amazon.com", "*.awsapps.com", "public.ecr.aws"]),
    ("@azure", &["*.azure.com", "*.azure.net", "*.windows.net", "login.microsoftonline.com", "graph.microsoft.com", "aka.ms", "*.azurecr.io", "*.azmk8s.io", "mcr.microsoft.com", "*.data.mcr.microsoft.com"]),
    ("@gcp", &["*.googleapis.com", "accounts.google.com", "dl.google.com", "gcr.io", "*.gcr.io", "*.pkg.dev", "*.gke.goog", "*.cloudproxy.app"]),
    ("@hetzner", &["api.hetzner.cloud", "api.hetzner.com", "*.your-objectstorage.com", "*.your-storagebox.de"]),
];

#[derive(Debug, Clone, PartialEq)]
enum Target {
    Any,
    Name(String),
    Subdomains(String),
    Net(IpAddr, u8),
}

#[derive(Debug, Clone, PartialEq)]
struct Rule {
    target: Target,
    ports: (u16, u16),
}

fn parse_ports(s: &str) -> Result<(u16, u16)> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let bad = || anyhow!("invalid port or port range {s:?}");
    let r = (a.parse().map_err(|_| bad())?, b.parse().map_err(|_| bad())?);
    if r.0 > r.1 {
        return Err(bad());
    }
    Ok(r)
}

fn parse_net(s: &str) -> Option<Target> {
    let (ip, len) = match s.split_once('/') {
        Some((ip, len)) => (ip, Some(len.parse::<u8>().ok()?)),
        None => (s, None),
    };
    let ip: IpAddr = ip.parse().ok()?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let len = len.unwrap_or(max);
    (len <= max).then_some(Target::Net(ip, len))
}

impl Rule {
    fn parse(s: &str) -> Result<Rule> {
        const ANY: (u16, u16) = (0, u16::MAX);
        if let Some(t) = parse_net(s) {
            return Ok(Rule { target: t, ports: ANY }); // covers bare IPv6
        }
        let (host, ports) = if let Some(rest) = s.strip_prefix('[') {
            let (h, rest) = rest.split_once(']').ok_or_else(|| anyhow!("missing ']' in {s:?}"))?;
            match rest.strip_prefix(':') {
                Some(p) => (h, parse_ports(p)?),
                None if rest.is_empty() => (h, ANY),
                None => bail!("unexpected text after ']' in {s:?}"),
            }
        } else {
            match s.rsplit_once(':') {
                Some((h, p)) => (h, parse_ports(p)?),
                None => (s, ANY),
            }
        };
        let target = if host == "*" {
            Target::Any
        } else if let Some(t) = parse_net(host) {
            t
        } else if let Some(d) = host.strip_prefix("*.") {
            Target::Subdomains(normalize(d)?)
        } else {
            Target::Name(normalize(host)?)
        };
        Ok(Rule { target, ports })
    }

    fn port_ok(&self, port: u16) -> bool {
        (self.ports.0..=self.ports.1).contains(&port)
    }

    fn matches_name(&self, name: &str, port: u16) -> bool {
        self.port_ok(port)
            && match &self.target {
                Target::Any => name != HOST_ALIAS,
                Target::Name(n) => n == name,
                Target::Subdomains(d) => name.strip_suffix(d.as_str()).is_some_and(|p| p.ends_with('.')),
                Target::Net(..) => false,
            }
    }

    /// Only explicit addresses match; `*` is handled by the callers.
    fn matches_ip(&self, ip: IpAddr, port: u16) -> bool {
        let Target::Net(net, len) = &self.target else { return false };
        self.port_ok(port)
            && match (net, ip) {
                (IpAddr::V4(n), IpAddr::V4(i)) => {
                    let m = u32::MAX.checked_shl(32 - *len as u32).unwrap_or(0);
                    u32::from(*n) & m == u32::from(i) & m
                }
                (IpAddr::V6(n), IpAddr::V6(i)) => {
                    let m = u128::MAX.checked_shl(128 - *len as u32).unwrap_or(0);
                    u128::from(*n) & m == u128::from(i) & m
                }
                _ => false,
            }
    }
}

pub fn normalize(name: &str) -> Result<String> {
    let n = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    let ok = !n.is_empty()
        && n.len() <= 253
        && n.split('.').all(|l| {
            !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
    if !ok {
        bail!("invalid host name {name:?}");
    }
    Ok(n)
}

fn expand(rules: &[String]) -> Result<Vec<Rule>> {
    let mut out = vec![];
    for r in rules {
        if r.starts_with('@') {
            let (_, hosts) = PRESETS.iter().find(|(n, _)| n == r).ok_or_else(|| {
                let known: Vec<_> = PRESETS.iter().map(|p| p.0).collect();
                anyhow!("unknown preset {r}; known presets: {}", known.join(" "))
            })?;
            for h in *hosts {
                out.push(Rule::parse(h)?);
            }
        } else {
            out.push(Rule::parse(r)?);
        }
    }
    Ok(out)
}

/// A policy with its rules parsed.
pub struct Compiled {
    default: Action,
    allow: Vec<Rule>,
    deny: Vec<Rule>,
}

impl Policy {
    pub fn compile(&self) -> Result<Compiled> {
        Ok(Compiled { default: self.default, allow: expand(&self.allow)?, deny: expand(&self.deny)? })
    }
}

impl Compiled {
    /// May the guest talk to this name? Resolved addresses still have to pass `check_ip`.
    pub fn check_name(&self, name: &str, port: u16) -> Result<(), String> {
        if self.deny.iter().any(|r| r.matches_name(name, port)) {
            return Err("matches a deny rule".into());
        }
        if self.allow.iter().any(|r| r.matches_name(name, port)) {
            return Ok(());
        }
        if name == HOST_ALIAS {
            return Err(format!("host access needs an explicit `{HOST_ALIAS}:{port}` rule"));
        }
        match self.default {
            Action::Allow => Ok(()),
            Action::Deny => Err("no allow rule matches".into()),
        }
    }

    /// Check a concrete address. `named` is true if it came from resolving a
    /// name that already passed `check_name`. Private addresses always need an
    /// explicit IP/CIDR rule, which also defeats DNS rebinding.
    pub fn check_ip(&self, ip: IpAddr, port: u16, named: bool, host_ips: &[IpAddr]) -> Result<(), String> {
        let ip = ip.to_canonical();
        let any = |rs: &[Rule]| rs.iter().any(|r| r.target == Target::Any && r.port_ok(port));
        if self.deny.iter().any(|r| r.matches_ip(ip, port)) || any(&self.deny) {
            return Err(format!("{ip} matches a deny rule"));
        }
        if self.allow.iter().any(|r| r.matches_ip(ip, port)) {
            return Ok(());
        }
        if !is_public(ip) || host_ips.contains(&ip) {
            return Err(format!("{ip} is a private or host address and has no explicit rule"));
        }
        if named || any(&self.allow) || self.default == Action::Allow {
            return Ok(());
        }
        Err("no allow rule matches".into())
    }

    /// Is a TLS server name acceptable on a connection opened to `host`?
    /// Catches domain fronting through shared CDNs.
    pub fn check_sni(&self, sni: &str, host: &str, port: u16) -> Result<(), String> {
        let Ok(sni) = normalize(sni) else { return Err("malformed TLS server name".into()) };
        if sni == host {
            return Ok(());
        }
        // Connections to an address allowed by an IP rule may use any name not denied.
        if host.parse::<IpAddr>().is_ok() {
            return match self.deny.iter().any(|r| r.matches_name(&sni, port)) {
                true => Err(format!("TLS server name {sni} matches a deny rule")),
                false => Ok(()),
            };
        }
        self.check_name(&sni, port).map_err(|e| format!("TLS server name {sni}: {e}"))
    }
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [x, y, z, _] = a.octets();
            !(matches!(x, 0 | 10 | 127 | 224..=255)
                || (x == 100 && (64..128).contains(&y))
                || (x == 169 && y == 254)
                || (x == 172 && (16..32).contains(&y))
                || (x == 192 && y == 168)
                || (x == 192 && y == 0 && z == 0)
                || (x == 198 && (18..20).contains(&y)))
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return is_public(v4.into());
            }
            let s = a.segments();
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                let b = a.octets(); // NAT64
                return is_public(Ipv4Addr::new(b[12], b[13], b[14], b[15]).into());
            }
            // Global unicast only, minus 6to4 and Teredo (both embed IPv4).
            s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && s[1] == 0) && a != Ipv6Addr::UNSPECIFIED
        }
    }
}

/// Result of looking for a server name in the first bytes a client sends.
#[derive(Debug, PartialEq)]
pub enum Sni {
    NotTls,
    NeedMore,
    Missing,
    Name(String),
}

pub fn parse_sni(b: &[u8]) -> Sni {
    if b.is_empty() {
        return Sni::NeedMore;
    }
    if b[0] != 22 || (b.len() > 1 && b[1] != 3) {
        return Sni::NotTls;
    }
    // The handshake message may be split over several records.
    let mut hs = vec![];
    let mut rest = b;
    loop {
        if hs.len() >= 4 {
            if hs[0] != 1 {
                return Sni::NotTls;
            }
            let n = u32::from_be_bytes([0, hs[1], hs[2], hs[3]]) as usize;
            if hs.len() >= 4 + n {
                hs.truncate(4 + n);
                break;
            }
        }
        if rest.len() < 5 {
            return Sni::NeedMore;
        }
        if rest[0] != 22 {
            return Sni::Missing;
        }
        let n = u16::from_be_bytes([rest[3], rest[4]]) as usize;
        if rest.len() < 5 + n {
            return Sni::NeedMore;
        }
        hs.extend(&rest[5..5 + n]);
        rest = &rest[5 + n..];
    }
    client_hello_sni(&hs[4..]).map_or(Sni::Missing, Sni::Name)
}

fn client_hello_sni(b: &[u8]) -> Option<String> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
        let (a, r) = b.split_at_checked(n)?;
        *b = r;
        Some(a)
    }
    fn vec16<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
        let n = take(b, 2)?;
        take(b, u16::from_be_bytes([n[0], n[1]]) as usize)
    }
    let mut b = b;
    take(&mut b, 34)?; // version, random
    let n = take(&mut b, 1)?[0];
    take(&mut b, n as usize)?; // session id
    vec16(&mut b)?; // cipher suites
    let n = take(&mut b, 1)?[0];
    take(&mut b, n as usize)?; // compression
    let mut exts = vec16(&mut b)?;
    while !exts.is_empty() {
        let kind = take(&mut exts, 2)?;
        let mut data = vec16(&mut exts)?;
        if kind == [0, 0] {
            let mut list = vec16(&mut data)?;
            if take(&mut list, 1)?[0] != 0 {
                return None;
            }
            return String::from_utf8(vec16(&mut list)?.to_vec()).ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(default: Action, allow: &[&str], deny: &[&str]) -> Compiled {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect();
        Policy { default, allow: v(allow), deny: v(deny) }.compile().unwrap()
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn names_ports_and_wildcards() {
        let c = p(Action::Deny, &["example.com:443", "*.foo.org", "x.net:8000-8010"], &["bad.foo.org"]);
        assert!(c.check_name("example.com", 443).is_ok());
        assert!(c.check_name("example.com", 80).is_err());
        assert!(c.check_name("notexample.com", 443).is_err());
        assert!(c.check_name("a.b.foo.org", 1).is_ok());
        assert!(c.check_name("foo.org", 1).is_err());
        assert!(c.check_name("evilfoo.org", 1).is_err());
        assert!(c.check_name("bad.foo.org", 1).is_err());
        assert!(c.check_name("x.net", 8010).is_ok());
        assert!(c.check_name("x.net", 8011).is_err());
    }

    #[test]
    fn private_addresses_need_explicit_rules() {
        let c = p(Action::Allow, &["*"], &[]);
        for a in ["127.0.0.1", "10.1.2.3", "169.254.169.254", "192.168.1.1", "::1", "fe80::1", "fd00::1",
                  "::ffff:127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::", "0.0.0.0", "::"] {
            assert!(c.check_ip(ip(a), 80, true, &[]).is_err(), "{a}");
        }
        assert!(c.check_ip(ip("1.1.1.1"), 80, false, &[]).is_ok());
        assert!(c.check_ip(ip("2606:4700::1"), 80, false, &[]).is_ok());
        assert!(c.check_ip(ip("1.1.1.1"), 80, true, &[ip("1.1.1.1")]).is_err());
        let c = p(Action::Deny, &["10.0.0.0/8:22", "[fd00::/8]:22"], &["10.9.0.0/16"]);
        assert!(c.check_ip(ip("10.1.2.3"), 22, false, &[]).is_ok());
        assert!(c.check_ip(ip("10.1.2.3"), 23, false, &[]).is_err());
        assert!(c.check_ip(ip("10.9.2.3"), 22, false, &[]).is_err());
        assert!(c.check_ip(ip("fd00::5"), 22, false, &[]).is_ok());
        assert!(c.check_ip(ip("8.8.8.8"), 22, false, &[]).is_err());
    }

    #[test]
    fn host_alias_is_never_implicit() {
        assert!(p(Action::Allow, &["*"], &[]).check_name(HOST_ALIAS, 80).is_err());
        let c = p(Action::Deny, &["host.internal:11434"], &[]);
        assert!(c.check_name(HOST_ALIAS, 11434).is_ok());
        assert!(c.check_name(HOST_ALIAS, 22).is_err());
    }

    #[test]
    fn deny_everything_covers_literals() {
        let c = p(Action::Allow, &[], &["*"]);
        assert!(c.check_name("a.com", 1).is_err());
        assert!(c.check_ip(ip("1.1.1.1"), 1, false, &[]).is_err());
    }

    #[test]
    fn bad_rules_are_rejected() {
        for r in ["", "a b", "x:99999", "x:9-1", "1.2.3.4/33", "@nope", "[::1", "https://x.com"] {
            assert!(Rule::parse(r).is_err() || expand(&[r.into()]).is_err(), "{r}");
        }
        for (n, _) in PRESETS {
            expand(&[n.to_string()]).unwrap();
        }
    }

    fn hello(name: &str) -> Vec<u8> {
        let n = name.as_bytes();
        let be = |x: usize| (x as u16).to_be_bytes();
        let mut ext = vec![0, 0];
        ext.extend(be(n.len() + 5));
        ext.extend(be(n.len() + 3));
        ext.push(0);
        ext.extend(be(n.len()));
        ext.extend(n);
        let mut b = vec![3, 3];
        b.extend([0; 32]);
        b.extend([0, 0, 2, 0x13, 1, 1, 0]);
        b.extend(be(ext.len()));
        b.extend(ext);
        let mut hs = vec![1, 0];
        hs.extend(be(b.len()));
        hs.extend(b);
        hs
    }

    #[test]
    fn sni() {
        let hs = hello("a.example");
        let rec = |d: &[u8]| [&[22, 3, 1][..], &(d.len() as u16).to_be_bytes(), d].concat();
        let whole = rec(&hs);
        assert_eq!(parse_sni(&whole), Sni::Name("a.example".into()));
        let split = [rec(&hs[..10]), rec(&hs[10..])].concat();
        assert_eq!(parse_sni(&split), Sni::Name("a.example".into()));
        for i in 0..whole.len() {
            assert_eq!(parse_sni(&whole[..i]), Sni::NeedMore, "{i}");
        }
        assert_eq!(parse_sni(b"GET / HTTP/1.1"), Sni::NotTls);
        let c = p(Action::Deny, &["cdn.com"], &[]);
        assert!(c.check_sni("cdn.com", "cdn.com", 443).is_ok());
        assert!(c.check_sni("evil.com", "cdn.com", 443).is_err());
    }
}
