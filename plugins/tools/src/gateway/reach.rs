//! Where a sign-in's requests may go: never to an address more private than
//! the MCP server's own. Each request's host is looked up once, its addresses
//! checked, and the connection made to those same addresses, so a name that
//! answers otherwise the second time reaches nothing it should not.

use anyhow::{Context, Result};
use std::net::{IpAddr, ToSocketAddrs};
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

/// The class of `address`.
pub fn class(address: IpAddr) -> Class {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            if v4.is_loopback() {
                Class::Loopback
            } else if v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0)
                || (a == 198 && (18..20).contains(&b))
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
            let first = v6.segments()[0];
            if v6.is_loopback() {
                Class::Loopback
            } else if v6.is_unspecified()
                || (first & 0xfe00) == 0xfc00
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

/// The most a sign-in for the MCP server at `url` may reach: the least
/// private of the server's own addresses.
pub fn ceiling(url: &str) -> Result<Class> {
    let server = vendetta_library::mcp::server_url(url)?;
    (server.host.as_str(), server.port)
        .to_socket_addrs()
        .with_context(|| format!("{} could not be looked up", server.host))?
        .map(|address| class(address.ip()))
        .min()
        .with_context(|| format!("{} has no address", server.host))
}

/// Looks a host up once and keeps only the addresses within `ceiling`; the
/// request connects to these alone.
#[derive(Debug)]
struct Within {
    ceiling: Class,
    inner: DefaultResolver,
}

impl Resolver for Within {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.inner.resolve(uri, config, timeout)?;
        let mut kept = self.empty();
        kept.truncate(0);
        for address in found
            .iter()
            .filter(|address| class(address.ip()) <= self.ceiling)
        {
            kept.push(*address);
        }
        if kept.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::other(format!(
                "{} is more private than the MCP server: refused",
                uri.host().unwrap_or_default()
            ))));
        }
        Ok(kept)
    }
}

/// An agent for one sign-in request: no redirect, no proxy, and no address
/// beyond `ceiling`.
pub fn agent(ceiling: Class, timeout: Duration) -> ureq::Agent {
    let config = vendetta_http::strict(timeout).proxy(None).build();
    ureq::Agent::with_parts(
        config,
        DefaultConnector::new(),
        Within {
            ceiling,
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
            ("0.0.0.0", Class::Private),
            ("fd7a:115c:a1e0::1", Class::Private),
            ("fe80::1", Class::Private),
            ("::ffff:10.0.0.1", Class::Private),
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
                let refused = agent(ceiling, timeout).get(&url).call().unwrap_err();
                assert!(
                    refused.to_string().contains("more private"),
                    "{url} {ceiling:?}: {refused}"
                );
            }
            assert!(agent(Class::Loopback, timeout).get(&url).call().is_ok());
        }
        assert_eq!(
            ceiling(&format!("http://127.0.0.1:{port}/mcp")).unwrap(),
            Class::Loopback
        );
    }
}
