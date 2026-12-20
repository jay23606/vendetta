//! What `vendetta mcp add` accepts: an HTTP(S) URL with no credential in it,
//! and headers whose values are secret references, never literals, but for a
//! few plain ones.

use crate::entries::{McpEntry, OauthClient};
use anyhow::{Result, bail, ensure};
use std::collections::BTreeMap;

/// Headers that carry no secret and may be given as they are.
pub const PLAIN_HEADERS: &[&str] = &[
    "accept",
    "accept-language",
    "content-type",
    "mcp-protocol-version",
    "user-agent",
];

/// Whether `value` names a secret rather than being one: `SCHEME://VAULT/ITEM[/FIELD]`.
pub fn is_reference(value: &str) -> bool {
    vendetta_credentials::SecretRef::parse(value).is_ok()
}

/// A piece of a header value: text kept as written, or a reference to read.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    Reference(&'a str),
}

/// The pieces of a header value: a bare reference, or text with one or more
/// `{SCHEME://VAULT/ITEM[/FIELD]}` in it (`Bearer {pass://Vault/Item}`).
/// `None` when braces are left open or hold no reference.
pub fn pieces(value: &str) -> Option<Vec<Piece<'_>>> {
    if is_reference(value) {
        return Some(vec![Piece::Reference(value)]);
    }
    let mut pieces = Vec::new();
    let mut rest = value;
    let mut found = false;
    while let Some(open) = rest.find('{') {
        let close = open + rest[open..].find('}')?;
        let inside = &rest[open + 1..close];
        if !is_reference(inside) {
            return None;
        }
        if open > 0 {
            pieces.push(Piece::Text(&rest[..open]));
        }
        pieces.push(Piece::Reference(inside));
        found = true;
        rest = &rest[close + 1..];
    }
    if !found || rest.contains('}') {
        return None;
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    Some(pieces)
}

/// The references a header value reads, none for a literal.
pub fn references_in(value: &str) -> Vec<&str> {
    pieces(value)
        .into_iter()
        .flatten()
        .filter_map(|piece| match piece {
            Piece::Reference(reference) => Some(reference),
            Piece::Text(_) => None,
        })
        .collect()
}

/// Whether a header value reads at least one reference and the rest is plain
/// text that holds no secret: short, with no long run of token characters.
pub fn is_header_reference(value: &str) -> bool {
    let Some(pieces) = pieces(value) else {
        return false;
    };
    let text: String = pieces
        .iter()
        .filter_map(|piece| match piece {
            Piece::Text(text) => Some(*text),
            Piece::Reference(_) => None,
        })
        .collect();
    let longest = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || "_-+/=.".contains(c)))
        .map(str::len)
        .max()
        .unwrap_or(0);
    text.len() <= 32 && longest < 20
}

fn loopback(host: &str) -> bool {
    host == "localhost" || host == "[::1]" || host.starts_with("127.")
}

/// Whether `host` is on the owner's tailnet: 100.64.0.0/10, fd7a:115c:a1e0::/48, or `*.ts.net`.
pub fn tailnet(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.to_ascii_lowercase().ends_with(".ts.net") {
        return true;
    }
    match bare.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(address)) => {
            let octets = address.octets();
            octets[0] == 100 && (64..128).contains(&octets[1])
        }
        Ok(std::net::IpAddr::V6(address)) => {
            let segments = address.segments();
            segments[..3] == [0xfd7a, 0x115c, 0xa1e0]
        }
        Err(_) => false,
    }
}

/// The entry for `name` at `url` with `headers`, or why it is refused.
pub fn entry(name: &str, url: &str, headers: BTreeMap<String, String>) -> Result<McpEntry> {
    ensure!(
        crate::discover::valid_name(name),
        "{name} is not a name: lowercase letters, digits and hyphens"
    );
    let Some((scheme, rest)) = url.split_once("://") else {
        bail!("{url} is not a URL: servers are reached over HTTP(S)");
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    ensure!(!authority.is_empty(), "{url} names no host");
    ensure!(
        !authority.contains('@'),
        "The URL carries a login: give it as a header reference"
    );
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                host
            } else {
                authority
            }
        });
    match scheme {
        "https" => {}
        "http" => ensure!(
            loopback(host) || tailnet(host),
            "{url} is not encrypted: only a server on this machine or your tailnet may use http"
        ),
        _ => bail!("{url}: servers are reached over HTTP(S)"),
    }
    for (header, value) in &headers {
        ensure!(
            !header.is_empty()
                && header
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "{header} is not a header name"
        );
        ensure!(
            is_header_reference(value)
                || PLAIN_HEADERS.contains(&header.to_ascii_lowercase().as_str()),
            "{header} must be a secret reference (`vendetta secret`), alone or in {{braces}} inside short text such as `Bearer {{pass://Vault/Item}}`, not a value"
        );
    }
    Ok(McpEntry {
        name: name.to_owned(),
        url: url.to_owned(),
        headers,
        oauth: false,
        client: None,
        caller: false,
        installed_ms: 0,
    })
}

/// Whether `url`'s host is this machine or on the tailnet: the only servers that may be
/// sent the caller's token.
pub fn caller_host(url: &str) -> bool {
    let authority = url.split_once("://").map_or("", |(_, rest)| {
        rest.split(['/', '?', '#']).next().unwrap_or_default()
    });
    let host = match authority.strip_prefix('[') {
        Some(rest) => format!("[{}]", rest.split(']').next().unwrap_or_default()),
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host)
            .to_owned(),
    };
    loopback(&host) || tailnet(&host)
}

/// The entry an `mcp_add` asks for.
pub fn from_add(add: &vendetta_protocol::rpc::library::McpAdd) -> Result<McpEntry> {
    let client = add.client_id.as_ref().map(|id| OauthClient {
        id: id.clone(),
        secret: add.client_secret.clone(),
    });
    ensure!(
        add.client_secret.is_none() || client.is_some(),
        "--client-secret needs --client-id"
    );
    let mut made = with_client(entry(&add.name, &add.url, add.headers.clone())?, client)?;
    if add.caller {
        ensure!(
            caller_host(&add.url),
            "--caller sends the caller's token to the server: only a server on this machine or your tailnet may have it"
        );
        made.caller = true;
    }
    Ok(made)
}

/// `entry` with the OAuth client the owner gave: an id, and a secret that is a reference.
pub fn with_client(mut entry: McpEntry, client: Option<OauthClient>) -> Result<McpEntry> {
    if let Some(client) = &client {
        ensure!(
            !client.id.is_empty() && !client.id.chars().any(char::is_whitespace),
            "The client id is empty or holds a space"
        );
        if let Some(secret) = &client.secret {
            ensure!(
                is_reference(secret),
                "The client secret must be a secret reference (`vendetta secret`), not a value"
            );
        }
    }
    entry.client = client;
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn a_header_may_hold_references_in_braces_inside_short_text() {
        let url = "https://mcp.example.com/mcp";
        for value in [
            "local://MCP/brave/token",
            "Bearer {pass://Homelab/Brave Browser MCP bearer token}",
            "Bearer {local://MCP/a/token}",
            "{local://MCP/a/user}:{local://MCP/a/pass}",
        ] {
            let made = entry("brave", url, headers(&[("Authorization", value)]));
            assert!(made.is_ok(), "{value}: {made:?}");
        }
        for value in [
            "Bearer abc123",
            "Bearer {not a reference}",
            "Bearer {local://MCP/a/token",
            "Bearer local://MCP/a/token}",
            "sk-live-0123456789abcdef0123456789 {local://MCP/a/token}",
            "{}",
        ] {
            assert!(
                entry("brave", url, headers(&[("Authorization", value)])).is_err(),
                "{value}"
            );
        }
        assert_eq!(
            references_in("{local://MCP/a/user}:{local://MCP/a/pass}"),
            ["local://MCP/a/user", "local://MCP/a/pass"]
        );
        assert_eq!(
            pieces("Bearer {local://MCP/a/token}").unwrap(),
            [
                Piece::Text("Bearer "),
                Piece::Reference("local://MCP/a/token")
            ]
        );
    }

    #[test]
    fn urls_and_headers_are_checked() {
        let ok = entry(
            "brave",
            "https://mcp.example.com/mcp",
            headers(&[
                ("Authorization", "local://MCP/brave/token"),
                ("Accept", "text/event-stream"),
            ]),
        );
        assert!(ok.is_ok());
        assert!(entry("a", "http://localhost:8080/mcp", headers(&[])).is_ok());
        for bad in [
            "http://mcp.example.com/mcp",
            "https://user:pw@mcp.example.com/",
            "ftp://x/y",
            "mcp.example.com",
        ] {
            assert!(entry("a", bad, headers(&[])).is_err(), "{bad}");
        }
        assert!(entry("A b", "https://x.test/", headers(&[])).is_err());
        let literal = entry("a", "https://x.test/", headers(&[("X-Api-Key", "abc123")]));
        assert!(
            literal
                .unwrap_err()
                .to_string()
                .contains("secret reference")
        );
    }

    #[test]
    fn an_oauth_client_secret_is_a_reference() {
        let base = || entry("a", "https://x.test/mcp", headers(&[])).unwrap();
        let client = |secret: Option<&str>| {
            Some(OauthClient {
                id: "id1".into(),
                secret: secret.map(str::to_owned),
            })
        };
        assert!(with_client(base(), client(None)).is_ok());
        assert!(with_client(base(), client(Some("local://MCP/a/secret"))).is_ok());
        assert!(with_client(base(), client(Some("hunter2"))).is_err());
        assert!(
            with_client(
                base(),
                Some(OauthClient {
                    id: "a b".into(),
                    secret: None
                })
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod caller_tests {
    use super::*;
    use vendetta_protocol::rpc::library::McpAdd;

    fn add(url: &str, caller: bool) -> McpAdd {
        McpAdd {
            name: "brave".into(),
            url: url.into(),
            headers: BTreeMap::new(),
            client_id: None,
            client_secret: None,
            caller,
        }
    }

    #[test]
    fn caller_is_refused_for_a_public_host_and_off_by_default() {
        for url in [
            "https://mcp.example.com/mcp",
            "https://100.128.0.1/mcp",
            "https://100.63.255.1/mcp",
            "https://notts.net/mcp",
            "https://fd7b::1/mcp",
        ] {
            let refused = from_add(&add(url, true)).unwrap_err().to_string();
            assert!(refused.contains("--caller"), "{url}: {refused}");
        }
        assert!(
            !from_add(&add("http://127.0.0.1:1/mcp", false))
                .unwrap()
                .caller
        );
    }

    #[test]
    fn caller_is_accepted_for_loopback_and_the_tailnet() {
        for url in [
            "http://127.0.0.1:47865/mcp",
            "http://localhost/mcp",
            "http://[::1]:80/mcp",
            "http://100.64.0.1:47865/mcp",
            "https://100.127.255.254/mcp",
            "http://[fd7a:115c:a1e0::1]:47865/mcp",
            "https://arch.tail1234.ts.net/mcp",
        ] {
            assert!(from_add(&add(url, true)).unwrap().caller, "{url}");
        }
    }
}
