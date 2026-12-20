//! Where a sign-in's requests may go: never to an address more private than
//! the MCP server's own. Each request's host is looked up once, its addresses
//! checked, and the connection made to those same addresses, so a name that
//! answers otherwise the second time reaches nothing it should not.

use anyhow::{Context, Result};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{DefaultConnector, NextTimeout},
};

/// How private an address is, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    /// On the internet.
    Public,
    /// A private network: RFC 1918, link-local (cloud metadata among them),
    /// shared address space (the tailnet), unique local IPv6, and the like.
    Private,
    /// This machine.
    Loopback,
}

/// The class of `address`. An unspecified address reaches this machine when
/// connected to, so it is this machine's.
pub fn class(address: IpAddr) -> Class {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            if v4.is_loopback() || a == 0 {
                Class::Loopback
            } else if v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && (c == 0 || c == 2))
                || (a == 198 && (18..20).contains(&b))
                || (a == 198 && b == 51 && c == 100)
                || (a == 203 && b == 0 && c == 113)
                || a >= 240
            {
                Class::Private
            } else {
                Class::Public
            }
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return class(IpAddr::V4(v4));
            }
            let segments = v6.segments();
            // NAT64's well-known prefix (64:ff9b::/96) reaches the IPv4 address it carries.
            if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                let [a, b] = segments[6].to_be_bytes();
                let [c, d] = segments[7].to_be_bytes();
                return class(IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, d)));
            }
            // A local NAT64 prefix (64:ff9b:1::/48) reaches whatever its network maps.
            if segments[..3] == [0x64, 0xff9b, 1] {
                return Class::Private;
            }
            let first = segments[0];
            if v6.is_loopback() || v6.is_unspecified() {
                Class::Loopback
            } else if (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || (first & 0xffc0) == 0xfec0
                || v6.is_multicast()
            {
                Class::Private
            } else {
                Class::Public
            }
        }
    }
}

impl Class {
    /// As a sign-in keeps it.
    pub fn name(self) -> &'static str {
        match self {
            Class::Public => "public",
            Class::Private => "private",
            Class::Loopback => "loopback",
        }
    }

    /// A kept name; anything else is the strictest.
    pub fn named(name: &str) -> Class {
        match name {
            "private" => Class::Private,
            "loopback" => Class::Loopback,
            _ => Class::Public,
        }
    }
}

/// What a sign-in may reach: nothing more private than `ceiling`, and the
/// MCP server's own host only at the addresses it was looked up at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub ceiling: Class,
    pinned: Option<(String, u16, Vec<SocketAddr>)>,
}

impl Reach {
    /// The MCP server at `url`, looked up once: its addresses' least private
    /// class is the ceiling, and its host is reached at those addresses alone,
    /// so a name that answers otherwise later changes nothing.
    pub fn of_server(url: &str) -> Result<Reach> {
        let server = vendetta_library::mcp::server_url(url)?;
        let found: Vec<SocketAddr> = (server.host.as_str(), server.port)
            .to_socket_addrs()
            .with_context(|| format!("{} could not be looked up", server.host))?
            .collect();
        let ceiling = found
            .iter()
            .map(|address| class(address.ip()))
            .min()
            .with_context(|| format!("{} has no address", server.host))?;
        let kept = found
            .into_iter()
            .filter(|address| class(address.ip()) <= ceiling)
            .collect();
        Ok(Reach {
            ceiling,
            pinned: Some((server.host, server.port, kept)),
        })
    }

    /// A ceiling kept from the sign-in, with nothing pinned.
    pub fn kept(ceiling: Class) -> Reach {
        Reach {
            ceiling,
            pinned: None,
        }
    }
}

/// Looks a host up once and keeps only the addresses within the ceiling; the
/// request connects to these alone. The server's own host is not looked up
/// again.
#[derive(Debug)]
struct Within {
    reach: Reach,
    inner: DefaultResolver,
}

impl Resolver for Within {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let host = uri
            .host()
            .unwrap_or_default()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
            Some("https") => 443,
            _ => 80,
        });
        let found: Vec<SocketAddr> = match &self.reach.pinned {
            Some((pinned, at, addresses)) if *pinned == host && *at == port => addresses.clone(),
            _ => self.inner.resolve(uri, config, timeout)?.to_vec(),
        };
        let mut kept = self.empty();
        kept.truncate(0);
        for address in found
            .iter()
            .filter(|address| class(address.ip()) <= self.reach.ceiling)
            .take(16)
        {
            kept.push(*address);
        }
        if kept.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::other(format!(
                "{host} is more private than the MCP server: refused"
            ))));
        }
        Ok(kept)
    }
}

/// An agent for one sign-in request: no redirect, no proxy, and no address
/// beyond `reach`.
pub fn agent(reach: &Reach, timeout: Duration) -> ureq::Agent {
    let config = vendetta_http::strict(timeout).proxy(None).build();
    ureq::Agent::with_parts(
        config,
        DefaultConnector::new(),
        Within {
            reach: reach.clone(),
            inner: DefaultResolver::default(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_classed_by_how_private_they_are() {
        for (address, expected) in [
            ("8.8.8.8", Class::Public),
            ("2606:4700::1111", Class::Public),
            ("127.0.0.1", Class::Loopback),
            ("::1", Class::Loopback),
            ("::ffff:127.0.0.1", Class::Loopback),
            ("10.1.2.3", Class::Private),
            ("172.16.0.1", Class::Private),
            ("192.168.1.1", Class::Private),
            ("169.254.169.254", Class::Private),
            ("100.100.100.100", Class::Private),
            ("0.0.0.0", Class::Loopback),
            ("0.1.2.3", Class::Loopback),
            ("::", Class::Loopback),
            ("::ffff:0.0.0.0", Class::Loopback),
            ("192.0.0.8", Class::Private),
            ("192.0.2.1", Class::Private),
            ("192.0.1.1", Class::Public),
            ("192.0.3.1", Class::Public),
            ("224.0.0.1", Class::Private),
            ("239.255.255.250", Class::Private),
            ("198.51.100.1", Class::Private),
            ("fd7a:115c:a1e0::1", Class::Private),
            ("fe80::1", Class::Private),
            ("::ffff:10.0.0.1", Class::Private),
            ("64:ff9b::10.0.0.1", Class::Private),
            ("64:ff9b::169.254.169.254", Class::Private),
            ("64:ff9b::127.0.0.1", Class::Loopback),
            ("64:ff9b::8.8.8.8", Class::Public),
            ("64:ff9b:1::8.8.8.8", Class::Private),
            ("64:ff9b:1:ffff::1", Class::Private),
            ("64:ff9b:2::1", Class::Public),
        ] {
            assert_eq!(class(address.parse().unwrap()), expected, "{address}");
        }
    }

    /// A request to an address more private than allowed never connects;
    /// one within it does.
    #[test]
    fn a_request_beyond_the_ceiling_is_refused_before_it_connects() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            for mut stream in listener.incoming().flatten() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
                );
            }
        });
        let timeout = Duration::from_secs(5);
        for host in ["127.0.0.1", "localhost"] {
            let url = format!("http://{host}:{port}/");
            for ceiling in [Class::Public, Class::Private] {
                let refused = agent(&Reach::kept(ceiling), timeout)
                    .get(&url)
                    .call()
                    .unwrap_err();
                assert!(
                    refused.to_string().contains("more private"),
                    "{url} {ceiling:?}: {refused}"
                );
            }
            assert!(
                agent(&Reach::kept(Class::Loopback), timeout)
                    .get(&url)
                    .call()
                    .is_ok()
            );
        }
        assert_eq!(
            Reach::of_server(&format!("http://127.0.0.1:{port}/mcp"))
                .unwrap()
                .ceiling,
            Class::Loopback
        );
        // The server's host is reached at the addresses it was looked up at,
        // never looked up again: a name no resolver knows still connects.
        let address: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let pinned = |ceiling| Reach {
            ceiling,
            pinned: Some(("mcp.invalid".into(), port, vec![address])),
        };
        let url = format!("http://mcp.invalid:{port}/");
        assert!(
            agent(&pinned(Class::Loopback), timeout)
                .get(&url)
                .call()
                .is_ok()
        );
        assert!(
            agent(&pinned(Class::Public), timeout)
                .get(&url)
                .call()
                .is_err()
        );
    }

    #[test]
    fn a_kept_class_reads_back_and_anything_else_is_the_strictest() {
        for class in [Class::Public, Class::Private, Class::Loopback] {
            assert_eq!(Class::named(class.name()), class);
        }
        assert_eq!(Class::named(""), Class::Public);
    }
}
