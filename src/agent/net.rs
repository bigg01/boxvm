//! Networking for a guest without a network card.
//!
//! DNS queries are answered locally with made-up addresses, and all TCP that
//! would leave the machine is redirected to a relay. The relay turns the
//! address back into a name and asks the host to connect. DNS never leaves the
//! guest, so it cannot be used to smuggle data out.

use super::dial;
use crate::proto::Hello;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Mutex};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

/// The guest's address and DNS server. 198.18.0.0/15 is reserved for testing.
pub const GATEWAY: Ipv4Addr = Ipv4Addr::new(198, 18, 0, 1);
const POOL: u32 = u32::from_be_bytes([198, 18, 1, 0]);
const POOL_SIZE: u32 = 0x1fe00;
const RELAY_PORT: u16 = 61080;
const DEV: &str = "dummy0";

pub fn configure() -> Result<()> {
    let sock = unsafe { OwnedFd::from_raw_fd(nix::errno::Errno::result(libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0))?) };
    let ifreq = |name: &str| {
        let mut r: libc::ifreq = unsafe { std::mem::zeroed() };
        for (d, s) in r.ifr_name.iter_mut().zip(name.bytes()) {
            *d = s as _;
        }
        r
    };
    let addr = |a: Ipv4Addr| -> libc::sockaddr {
        let mut s: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        s.sin_family = libc::AF_INET as _;
        s.sin_addr.s_addr = u32::from(a).to_be();
        unsafe { std::mem::transmute(s) }
    };
    let ioctl = |what: &str, req: libc::c_ulong, arg: *const libc::c_void| -> Result<()> {
        let r = unsafe { libc::ioctl(sock.as_raw_fd(), req as _, arg) };
        nix::errno::Errno::result(r).map(drop).with_context(|| what.to_string())
    };
    let up = |name: &str| {
        let mut r = ifreq(name);
        r.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as _;
        ioctl("interface up", 0x8914, &r as *const _ as _)
    };
    up("lo")?;
    let mut r = ifreq(DEV);
    r.ifr_ifru.ifru_addr = addr(GATEWAY);
    ioctl("set address", 0x8916, &r as *const _ as _)?;
    r.ifr_ifru.ifru_netmask = addr(Ipv4Addr::new(255, 254, 0, 0));
    ioctl("set netmask", 0x891c, &r as *const _ as _)?;
    up(DEV)?;
    // A default route, so that connect() to any address gets as far as nftables.
    let dev = std::ffi::CString::new(DEV)?;
    let mut rt: libc::rtentry = unsafe { std::mem::zeroed() };
    rt.rt_dst = addr(Ipv4Addr::UNSPECIFIED);
    rt.rt_genmask = addr(Ipv4Addr::UNSPECIFIED);
    rt.rt_flags = 1; // RTF_UP
    rt.rt_dev = dev.as_ptr() as _;
    ioctl("default route", 0x890b, &rt as *const _ as _)?;
    nft::redirect(DEV, RELAY_PORT).context("nftables")
}

/// Installs, for local programs and for containers behind a bridge:
/// `[fib daddr] oifname "dummy0" meta l4proto tcp redirect to :PORT`
mod nft {
    use super::*;

    fn attr(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend((data.len() as u16 + 4).to_ne_bytes());
        v.extend(kind.to_ne_bytes());
        v.extend(data);
        v.resize(v.len().next_multiple_of(4), 0);
        v
    }
    fn nest(kind: u16, items: &[Vec<u8>]) -> Vec<u8> {
        attr(kind | 0x8000, &items.concat())
    }
    fn be(kind: u16, v: u32) -> Vec<u8> {
        attr(kind, &v.to_be_bytes())
    }
    fn text(kind: u16, s: &str) -> Vec<u8> {
        attr(kind, format!("{s}\0").as_bytes())
    }
    fn expr(name: &str, data: &[Vec<u8>]) -> Vec<u8> {
        nest(1, &[text(1, name), nest(2, data)])
    }
    fn equals(value: &[u8]) -> Vec<u8> {
        expr("cmp", &[be(1, 1), be(2, 0), nest(3, &[attr(1, value)])])
    }
    fn message(kind: u16, flags: u16, seq: u32, family: u8, res: u16, body: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend((body.len() as u32 + 20).to_ne_bytes());
        v.extend(kind.to_ne_bytes());
        v.extend((flags | 1).to_ne_bytes()); // NLM_F_REQUEST
        v.extend(seq.to_ne_bytes());
        v.extend([0; 4]);
        v.extend([family, 0]);
        v.extend(res.to_be_bytes());
        v.extend(body);
        v
    }

    pub fn redirect(dev: &str, port: u16) -> Result<()> {
        const TABLE: &str = "boxvm";
        const NFT: u16 = 10 << 8;
        let mut ifname = [0u8; 16];
        ifname[..dev.len()].copy_from_slice(dev.as_bytes());
        let mut bodies = vec![(NFT, text(1, TABLE))];
        for (chain, hook) in [("prerouting", 0), ("output", 3)] {
            let hook = nest(4, &[be(1, hook), be(2, -100i32 as u32)]);
            bodies.push((NFT | 3, [text(1, TABLE), text(3, chain), hook, text(7, "nat")].concat()));
        }
        for chain in ["prerouting", "output"] {
            // The kernel only accepts fib lookups before routing; afterwards the
            // outgoing interface is known anyway.
            let route = match chain {
                "prerouting" => expr("fib", &[be(1, 1), be(2, 2), be(3, 2)]),
                _ => expr("meta", &[be(1, 1), be(2, 7)]),
            };
            let l4proto = expr("meta", &[be(1, 1), be(2, 16)]);
            let load_port = expr("immediate", &[be(1, 1), nest(2, &[attr(1, &port.to_be_bytes())])]);
            let redir = expr("redir", &[be(1, 1), be(2, 1)]);
            let exprs = nest(4, &[route, equals(&ifname), l4proto, equals(&[libc::IPPROTO_TCP as u8]), load_port, redir]);
            bodies.push((NFT | 6, [text(1, TABLE), text(2, chain), exprs].concat()));
        }
        let mut batch = message(0x10, 0, 0, 0, 10, &[]);
        let n = bodies.len();
        for (i, (kind, body)) in bodies.into_iter().enumerate() {
            // ACK | CREATE | APPEND
            batch.extend(message(kind, 4 | 0x400 | 0x800, i as u32 + 1, libc::AF_INET as u8, 0, &body));
        }
        batch.extend(message(0x11, 0, n as u32 + 1, 0, 10, &[]));

        let fd = unsafe { libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, libc::NETLINK_NETFILTER) };
        let mut sock = unsafe { std::fs::File::from_raw_fd(nix::errno::Errno::result(fd)?) };
        sock.write_all(&batch)?;
        let mut acks = 0;
        let mut buf = [0u8; 16384];
        while acks < n {
            let len = sock.read(&mut buf)?;
            let mut b = &buf[..len];
            while b.len() >= 20 {
                let size = u32::from_ne_bytes(b[..4].try_into()?) as usize;
                if u16::from_ne_bytes(b[4..6].try_into()?) == 2 {
                    let err = i32::from_ne_bytes(b[16..20].try_into()?);
                    if err != 0 {
                        let seq = u32::from_ne_bytes(b[8..12].try_into()?);
                        bail!("message {seq}: {}", std::io::Error::from_raw_os_error(-err));
                    }
                    acks += 1;
                }
                b = &b[size.next_multiple_of(4).clamp(20, b.len())..];
            }
        }
        Ok(())
    }
}

/// Which made-up address stands for which name.
#[derive(Default)]
struct Names {
    by_name: HashMap<String, u32>,
    by_slot: HashMap<u32, String>,
    next: u32,
}

impl Names {
    fn address(&mut self, name: &str) -> Ipv4Addr {
        if let Some(s) = self.by_name.get(name) {
            return Ipv4Addr::from(POOL + s);
        }
        let slot = self.next % POOL_SIZE;
        self.next = self.next.wrapping_add(1);
        if let Some(old) = self.by_slot.insert(slot, name.to_string()) {
            self.by_name.remove(&old);
        }
        self.by_name.insert(name.to_string(), slot);
        Ipv4Addr::from(POOL + slot)
    }
    fn name(&self, ip: Ipv4Addr) -> Option<&String> {
        self.by_slot.get(&u32::from(ip).checked_sub(POOL)?)
    }
}

/// Answers A queries; everything else gets an empty, successful reply.
fn answer(q: &[u8], names: &mut Names) -> Option<Vec<u8>> {
    if q.len() < 17 || q[2] & 0xf8 != 0 || q[4..6] != [0, 1] {
        return None;
    }
    let (mut i, mut labels) = (12, vec![]);
    loop {
        let n = *q.get(i)? as usize;
        i += 1;
        if n == 0 {
            break;
        }
        if n > 63 {
            return None;
        }
        labels.push(std::str::from_utf8(q.get(i..i + n)?).ok()?.to_ascii_lowercase());
        i += n;
    }
    let kind = q.get(i..i + 4)?;
    let mut r = Vec::from(&q[..i + 4]);
    r[2] = 0x84 | (q[2] & 1);
    r[3] = 0x80;
    r[6..12].fill(0);
    if kind == [0, 1, 0, 1] && !labels.is_empty() {
        r[7] = 1;
        r.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        r.extend(names.address(&labels.join(".")).octets());
    }
    Some(r)
}

pub async fn serve(host_port: u32) -> Result<()> {
    let names = Arc::new(Mutex::new(Names::default()));
    let dns = UdpSocket::bind((GATEWAY, 53)).await?;
    let n = names.clone();
    tokio::spawn(async move {
        let mut buf = [0; 1500];
        loop {
            let Ok((len, from)) = dns.recv_from(&mut buf).await else { continue };
            let reply = answer(&buf[..len], &mut n.lock().unwrap());
            if let Some(r) = reply {
                let _ = dns.send_to(&r, from).await;
            }
        }
    });
    let relay = TcpListener::bind((Ipv4Addr::UNSPECIFIED, RELAY_PORT)).await?;
    tokio::spawn(async move {
        loop {
            let Ok((c, _)) = relay.accept().await else {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                continue;
            };
            let names = names.clone();
            tokio::spawn(async move {
                let _ = forward(c, &names, host_port).await;
            });
        }
    });
    Ok(())
}

async fn forward(mut c: TcpStream, names: &Mutex<Names>, host_port: u32) -> Result<()> {
    let _ = c.set_nodelay(true);
    let dst = original_dst(&c)?;
    let host = names.lock().unwrap().name(*dst.ip()).cloned().unwrap_or_else(|| dst.ip().to_string());
    let mut s = match dial(host_port, &Hello::Tcp { host, port: dst.port() }).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("boxvm-agent: cannot reach the host: {e:#}");
            return Err(e);
        }
    };
    tokio::io::copy_bidirectional(&mut c, &mut s).await?;
    Ok(())
}

fn original_dst(c: &TcpStream) -> Result<SocketAddrV4> {
    const SO_ORIGINAL_DST: i32 = 80;
    let mut a: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut len = size_of_val(&a) as libc::socklen_t;
    let r = unsafe { libc::getsockopt(c.as_raw_fd(), libc::SOL_IP, SO_ORIGINAL_DST, &mut a as *mut _ as _, &mut len) };
    nix::errno::Errno::result(r)?;
    Ok(SocketAddrV4::new(Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)), u16::from_be(a.sin_port)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(kind: u8) -> Vec<u8> {
        let mut q = vec![0xab, 0xcd, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        q.extend(b"\x07Example\x03com\x00\x00");
        q.extend([kind, 0, 1]);
        q
    }

    #[test]
    fn dns() {
        let mut n = Names::default();
        let r = answer(&query(1), &mut n).unwrap();
        assert_eq!(r[..8], [0xab, 0xcd, 0x85, 0x80, 0, 1, 0, 1]);
        let ip = Ipv4Addr::from(<[u8; 4]>::try_from(&r[r.len() - 4..]).unwrap());
        assert_eq!(n.name(ip).unwrap(), "example.com");
        assert_eq!(n.address("example.com"), ip);
        assert_ne!(n.address("other.com"), ip);
        assert_eq!(answer(&query(28), &mut n).unwrap()[7], 0);
        for i in 0..query(1).len() {
            answer(&query(1)[..i], &mut n);
        }
    }

    #[test]
    fn pool_wraps() {
        let mut n = Names::default();
        let first = n.address("first");
        for i in 0..POOL_SIZE {
            let a = n.address(&format!("h{i}"));
            assert!(a.octets()[0] == 198 && matches!(a.octets()[1], 18 | 19) && a != GATEWAY);
        }
        assert_ne!(n.name(first).unwrap(), "first");
    }
}
