//! What `vendetta mcp add` accepts: an HTTP(S) URL with no credential in it,
//! and headers whose values are secret references, never literals, but for a
//! few plain ones.

use crate::entries::McpEntry;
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

/// Whether `value` names a secret rather than being one: `scheme://...`.
pub fn is_reference(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    !rest.is_empty()
        && scheme.starts_with(|c: char| c.is_ascii_lowercase())
        && scheme
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '.' | '-'))
}

fn loopback(host: &str) -> bool {
    host == "localhost" || host == "[::1]" || host.starts_with("127.")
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
            loopback(host),
            "{url} is not encrypted: only a server on this machine may use http"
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
            is_reference(value) || PLAIN_HEADERS.contains(&header.to_ascii_lowercase().as_str()),
            "{header} must be a secret reference (`vendetta secret`), not a value"
        );
    }
    Ok(McpEntry {
        name: name.to_owned(),
        url: url.to_owned(),
        headers,
        oauth: false,
        installed_ms: 0,
    })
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
    fn urls_and_headers_are_checked() {
        let ok = entry(
            "brave",
            "https://mcp.example.com/mcp",
            headers(&[
                ("Authorization", "local://MCP/brave#token"),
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
}
