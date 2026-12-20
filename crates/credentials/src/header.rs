//! Header values that read secrets: a bare reference, or text with
//! `{SCHEME://VAULT/ITEM[/FIELD]}` in it. One rule for `vendetta mcp add`, the
//! gateway that reads them, and a harness's servers taken into the library.

/// Whether `value` names a secret rather than being one: `SCHEME://VAULT/ITEM[/FIELD]`.
pub fn is_reference(value: &str) -> bool {
    crate::SecretRef::parse(value).is_ok()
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
        // A closing brace with no opening one is not text a reference sits in.
        if rest[..open].contains('}') {
            return None;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_reads_references_and_holds_no_secret() {
        for good in [
            "pass://Vault/Item",
            "{pass://Vault/Item}",
            "Bearer {local://MCP/x/token}",
            "{a://b/c}:{a://b/d}",
        ] {
            assert!(is_header_reference(good), "{good}");
        }
        for bad in [
            "Bearer {pass://a/b",
            "Bearer sk-live-0123456789abcdef{a://b/c}",
            "Bearer sk-live-0123456789abcdefghij {a://b/c}",
            "x} {local://a/b}",
            "{local://a/b} }",
            "{not a reference}",
            "Bearer abc",
            "",
        ] {
            assert!(!is_header_reference(bad), "{bad}");
        }
    }
}
