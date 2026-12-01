//! Proactive protection: `[security]` settings and block list addresses.
//! A block list rule is an address (`203.0.113.7`) or a subnet (`203.0.113.0/24`,
//! `2001:db8::/32`).

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

fn default_form_limit() -> u32 {
    10
}

fn default_login_limit() -> u32 {
    20
}

fn yes() -> bool {
    true
}

/// `[security]` in `bystrex.toml`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SecurityConfig {
    /// Proxies in front of the server: the `X-Forwarded-For` address is taken only from them.
    #[serde(default)]
    pub trusted_proxies: Vec<String>,
    /// Web form submissions from one address per minute; 0 means no limit.
    #[serde(default = "default_form_limit")]
    pub form_limit: u32,
    /// Admin login attempts from one address per minute; 0 means no limit.
    #[serde(default = "default_login_limit")]
    pub login_limit: u32,
    /// The `X-Content-Type-Options`, `Referrer-Policy`, `X-Frame-Options` headers,
    /// and over HTTPS `Strict-Transport-Security`.
    #[serde(default = "yes")]
    pub headers: bool,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            trusted_proxies: Vec::new(),
            form_limit: default_form_limit(),
            login_limit: default_login_limit(),
            headers: true,
        }
    }
}

impl SecurityConfig {
    pub fn problems(&self) -> Vec<String> {
        self.trusted_proxies
            .iter()
            .filter(|p| IpNet::parse(p).is_none())
            .map(|p| {
                format!("security.trusted_proxies: \"{p}\" is neither an address nor a subnet")
            })
            .collect()
    }

    pub fn proxies(&self) -> Vec<IpNet> {
        self.trusted_proxies
            .iter()
            .filter_map(|p| IpNet::parse(p))
            .collect()
    }
}

/// An address or subnet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    addr: IpAddr,
    prefix: u8,
}

fn bits(addr: IpAddr) -> (u128, u8) {
    match addr {
        IpAddr::V4(v4) => (u128::from(u32::from(v4)), 32),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => (u128::from(u32::from(v4)), 32),
            None => (u128::from(v6), 128),
        },
    }
}

impl IpNet {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, prefix)) => (
                addr.parse::<IpAddr>().ok()?,
                Some(prefix.parse::<u8>().ok()?),
            ),
            None => (text.parse::<IpAddr>().ok()?, None),
        };
        let (_, width) = bits(addr);
        let prefix = prefix.unwrap_or(width);
        (prefix <= width).then_some(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let (net, width) = bits(self.addr);
        let (host, host_width) = bits(ip);
        if width != host_width {
            return false;
        }
        let shift = u32::from(width - self.prefix);
        let mask = if shift >= 128 { 0 } else { u128::MAX << shift };
        let mask = if width == 32 {
            mask & u128::from(u32::MAX)
        } else {
            mask
        };
        net & mask == host & mask
    }
}

impl std::fmt::Display for IpNet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (_, width) = bits(self.addr);
        if self.prefix == width {
            write!(f, "{}", self.addr)
        } else {
            write!(f, "{}/{}", self.addr, self.prefix)
        }
    }
}

/// Client address: the direct connection address or, if it came from a trusted
/// proxy, the last `X-Forwarded-For` address that does not belong to a proxy.
pub fn client_ip(peer: IpAddr, forwarded: Option<&str>, proxies: &[IpNet]) -> IpAddr {
    let trusted = |ip: IpAddr| proxies.iter().any(|p| p.contains(ip));
    if !trusted(peer) {
        return peer;
    }
    let chain = forwarded.unwrap_or_default().split(',').rev();
    for hop in chain.map(str::trim).filter(|h| !h.is_empty()) {
        match hop.parse::<IpAddr>() {
            Ok(ip) if trusted(ip) => continue,
            Ok(ip) => return ip,
            Err(_) => break,
        }
    }
    peer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn nets() {
        let net = IpNet::parse("203.0.113.0/24").unwrap();
        assert!(net.contains(ip("203.0.113.77")));
        assert!(!net.contains(ip("203.0.114.1")));
        assert!(net.contains(ip("::ffff:203.0.113.5")));
        assert!(IpNet::parse("0.0.0.0/0").unwrap().contains(ip("8.8.8.8")));
        let v6 = IpNet::parse("2001:db8::/32").unwrap();
        assert!(v6.contains(ip("2001:db8:1::5")) && !v6.contains(ip("2001:db9::1")));
        assert!(IpNet::parse("10.0.0.1/33").is_none() && IpNet::parse("host").is_none());
        assert_eq!(IpNet::parse("10.0.0.1").unwrap().to_string(), "10.0.0.1");
        assert_eq!(net.to_string(), "203.0.113.0/24");
    }

    #[test]
    fn client_behind_proxy() {
        let proxies = [
            IpNet::parse("127.0.0.1").unwrap(),
            IpNet::parse("10.0.0.0/8").unwrap(),
        ];
        let peer = ip("127.0.0.1");
        assert_eq!(
            client_ip(peer, Some("198.51.100.4, 10.1.1.1"), &proxies),
            ip("198.51.100.4")
        );
        // A forged header from the client does not help: the nearest foreign address is taken.
        assert_eq!(
            client_ip(peer, Some("1.1.1.1, 198.51.100.4"), &proxies),
            ip("198.51.100.4")
        );
        // Not from a proxy: the header is not read.
        assert_eq!(
            client_ip(ip("198.51.100.9"), Some("1.1.1.1"), &proxies),
            ip("198.51.100.9")
        );
        assert_eq!(client_ip(peer, None, &proxies), peer);
    }
}
