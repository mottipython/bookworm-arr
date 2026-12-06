//! The caller's address behind a reverse proxy: `X-Forwarded-For` counts only when a trusted proxy sent it.
use std::net::IpAddr;

/// Proxy hops looked at, from the right.
const MAX_HOPS: usize = 16;
/// Longest address worth parsing, such as `[ffff:...:ffff%eth0]:65535`.
const MAX_ENTRY: usize = 64;

/// The proxies from `BOOKWORM_TRUSTED_PROXIES`, as address and prefix length. Empty trusts nobody.
#[derive(Debug, Default, PartialEq)]
pub struct Trusted(Vec<(IpAddr, u8)>);

impl Trusted {
    /// Comma-separated addresses and CIDR ranges, such as `172.18.0.0/16, ::1`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let nets = raw
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| net(s).ok_or_else(|| format!("BOOKWORM_TRUSTED_PROXIES: {s:?} is not an address or CIDR range")))
            .collect::<Result<_, _>>()?;
        Ok(Self(nets))
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.0.iter().any(|&(base, len)| match (base, ip) {
            (IpAddr::V4(b), IpAddr::V4(i)) => mask(u32::from(b).into(), len, 32) == mask(u32::from(i).into(), len, 32),
            (IpAddr::V6(b), IpAddr::V6(i)) => mask(b.into(), len, 128) == mask(i.into(), len, 128),
            _ => false,
        })
    }

    /// The client: the socket peer, unless it is a trusted proxy and `forwarded_for` names someone further out.
    /// Walks right to left past trusted proxies; anything unreadable falls back to the peer.
    pub fn client(&self, peer: IpAddr, forwarded_for: Option<&str>) -> IpAddr {
        let peer = peer.to_canonical();
        let Some(header) = forwarded_for.filter(|_| self.contains(peer)) else {
            return peer;
        };
        for entry in header.rsplit(',').take(MAX_HOPS) {
            match hop(entry.trim()) {
                Some(ip) if self.contains(ip) => continue,
                Some(ip) => return ip,
                None => return peer,
            }
        }
        peer
    }
}

fn net(s: &str) -> Option<(IpAddr, u8)> {
    let (addr, len) = s.split_once('/').map_or((s, None), |(a, l)| (a, Some(l)));
    let addr: IpAddr = addr.parse().ok()?;
    let bits = if addr.is_ipv4() { 32 } else { 128 };
    let len = match len {
        Some(l) => l.parse::<u8>().ok().filter(|&l| l <= bits)?,
        None => bits,
    };
    match addr.to_canonical() {
        IpAddr::V4(v4) if addr.is_ipv6() => Some((v4.into(), len.checked_sub(96)?)),
        a => Some((a, len)),
    }
}

fn mask(value: u128, len: u8, bits: u8) -> u128 {
    if len == 0 { 0 } else { value >> (bits - len) }
}

/// One `X-Forwarded-For` entry: a bare address, or one with a port as some proxies send.
fn hop(entry: &str) -> Option<IpAddr> {
    if entry.len() > MAX_ENTRY {
        return None;
    }
    entry
        .parse::<IpAddr>()
        .or_else(|_| entry.parse::<std::net::SocketAddr>().map(|s| s.ip()))
        .ok()
        .map(|ip| ip.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn unset_trusts_nobody() {
        let none = Trusted::parse("").unwrap();
        assert_eq!(none, Trusted::default());
        assert_eq!(none.client(ip("10.0.0.2"), Some("1.2.3.4")), ip("10.0.0.2"));
    }

    #[test]
    fn spoofed_header_from_an_untrusted_peer_is_ignored() {
        let t = Trusted::parse("10.0.0.1").unwrap();
        assert_eq!(t.client(ip("203.0.113.9"), Some("1.2.3.4")), ip("203.0.113.9"));
    }

    #[test]
    fn walks_past_trusted_proxies_from_the_right() {
        let t = Trusted::parse("10.0.0.0/8, 192.168.1.5").unwrap();
        let peer = ip("10.0.0.1");
        assert_eq!(t.client(peer, Some("1.2.3.4")), ip("1.2.3.4"));
        assert_eq!(
            t.client(peer, Some("6.6.6.6, 1.2.3.4, 192.168.1.5, 10.9.9.9")),
            ip("1.2.3.4")
        );
        assert_eq!(t.client(peer, Some("10.1.1.1, 192.168.1.5")), peer);
        assert_eq!(t.client(peer, None), peer);
    }

    #[test]
    fn ipv6_and_mapped_addresses() {
        let t = Trusted::parse("fd00::/8, ::1, 172.18.0.0/16").unwrap();
        assert!(t.contains(ip("fd12::5")));
        assert!(!t.contains(ip("fe80::1")));
        assert!(t.contains(ip("::ffff:172.18.3.4")));
        assert_eq!(t.client(ip("::1"), Some("2001:db8::7")), ip("2001:db8::7"));
        assert_eq!(
            t.client(ip("::ffff:172.18.0.2"), Some("[2001:db8::7]:4431")),
            ip("2001:db8::7")
        );
        assert_eq!(t.client(ip("fd00::1"), Some("198.51.100.4:51000")), ip("198.51.100.4"));
    }

    #[test]
    fn cidr_edges() {
        let t = Trusted::parse("192.168.0.0/23,0.0.0.0/0").unwrap();
        assert!(t.contains(ip("8.8.8.8")));
        let t = Trusted::parse("192.168.0.0/23").unwrap();
        assert!(t.contains(ip("192.168.1.255")));
        assert!(!t.contains(ip("192.168.2.0")));
        assert!(!t.contains(ip("::ffff:192.168.2.0")));
        assert!(Trusted::parse("::ffff:10.0.0.0/104").unwrap().contains(ip("10.1.2.3")));
    }

    #[test]
    fn garbage_is_refused_or_falls_back() {
        for bad in [
            "10.0.0.0/33",
            "::/129",
            "proxy",
            "10.0.0.1/",
            "10.0.0.1/-1",
            "1.2.3.4 5.6.7.8",
        ] {
            assert!(Trusted::parse(bad).is_err(), "{bad}");
        }
        let t = Trusted::parse("10.0.0.1").unwrap();
        let peer = ip("10.0.0.1");
        for header in [
            "unknown",
            "",
            "1.2.3.4, ",
            "1.2.3.4,junk",
            &"9".repeat(10_000),
            "1.2.3.4, 10.0.0.1, x",
        ] {
            assert_eq!(t.client(peer, Some(header)), peer, "{header}");
        }
        let long = format!("1.2.3.4{}", ",10.0.0.1".repeat(40));
        assert_eq!(t.client(peer, Some(&long)), peer);
    }
}
