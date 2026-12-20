//! A skill that may embed secrets: a file named like a credential, or
//! content shaped like a token, is flagged. The owner sees the flagged file
//! and confirms it by its path and SHA-256, or the install is refused.
//! Reasons name the file, never what matched.
use crate::files::File;
use regex::bytes::Regex;
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::OnceLock};

/// A file the scan flagged, named by path and the digest the owner confirms.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flag {
    pub path: String,
    pub sha256: String,
    pub reason: String,
}

/// What `files` hold that the owner must confirm.
pub fn flags(files: &[File]) -> Vec<Flag> {
    files
        .iter()
        .filter_map(|file| {
            let reason = named(Path::new(&file.path)).or_else(|| {
                secret_shaped(&file.bytes)
                    .then_some("holds something shaped like a token or a private key")
            })?;
            Some(Flag {
                path: file.path.clone(),
                sha256: file.sha256(),
                reason: reason.to_owned(),
            })
        })
        .collect()
}

/// The flags the owner did not confirm by path and SHA-256.
pub fn unconfirmed<'a>(flags: &'a [Flag], confirmed: &[(String, String)]) -> Vec<&'a Flag> {
    flags
        .iter()
        .filter(|flag| {
            !confirmed
                .iter()
                .any(|(path, sha)| *path == flag.path && *sha == flag.sha256)
        })
        .collect()
}

/// Why a file's name alone refuses its skill.
pub fn named(path: &Path) -> Option<&'static str> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let credential = name.starts_with(".env")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".p12")
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("id_ecdsa")
        || name.contains("credentials")
        || name.ends_with(".sqlite")
        || name.ends_with(".db");
    credential.then_some("is named like a credential or a database")
}

fn patterns() -> &'static Regex {
    static PATTERNS: OnceLock<Regex> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        Regex::new(concat!(
            r"sk-ant-[A-Za-z0-9_\-]{20,}",
            r"|sk-[A-Za-z0-9]{32,}",
            r"|gh[pousr]_[A-Za-z0-9]{30,}",
            r"|github_pat_[A-Za-z0-9_]{30,}",
            r"|glpat-[A-Za-z0-9_\-]{16,}",
            r"|xox[abposr]-[A-Za-z0-9\-]{10,}",
            r"|AKIA[0-9A-Z]{16}",
            r"|-----BEGIN [A-Z ]*PRIVATE KEY-----",
            r#"|(?i)(api[_-]?key|token|secret|password|bearer)["']?\s*[:=]\s*["'][A-Za-z0-9_\-+/=.]{24,}["']"#,
        ))
        .expect("the scan's patterns compile")
    })
}

/// Whether content holds something shaped like a token or a private key.
pub fn secret_shaped(content: &[u8]) -> bool {
    patterns().is_match(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_shapes_are_found_and_prose_is_not() {
        for secret in [
            format!("key = sk-ant-api03-{}", "x".repeat(30)),
            format!("ghp_{}", "A".repeat(36)),
            "glpat-abcdefghijklmnop1234".to_owned(),
            "AKIAABCDEFGHIJKLMNOP".to_owned(),
            "-----BEGIN OPENSSH PRIVATE KEY-----".to_owned(),
            format!("\"api_key\": \"{}\"", "z".repeat(30)),
        ] {
            assert!(secret_shaped(secret.as_bytes()), "{secret}");
        }
        for prose in [
            "Set your token in the environment: export TOKEN=...",
            "password: \"changeme\"",
            "Use `gh auth token` to print a token.",
        ] {
            assert!(!secret_shaped(prose.as_bytes()), "{prose}");
        }
        assert!(named(Path::new("a/.env.local")).is_some());
        assert!(named(Path::new("deploy.pem")).is_some());
        assert!(named(Path::new("SKILL.md")).is_none());
        assert!(named(Path::new("design-tokens.md")).is_none());
    }

    #[test]
    fn a_flagged_file_needs_its_path_and_digest() {
        let files = [
            File {
                path: "SKILL.md".into(),
                mode: 0o644,
                bytes: b"fine".to_vec(),
            },
            File {
                path: ".env".into(),
                mode: 0o644,
                bytes: b"A=1".to_vec(),
            },
        ];
        let flagged = flags(&files);
        assert_eq!(flagged.len(), 1);
        assert_eq!(unconfirmed(&flagged, &[]).len(), 1);
        assert_eq!(
            unconfirmed(&flagged, &[(".env".into(), "00".into())]).len(),
            1
        );
        let right = (".env".to_owned(), files[1].sha256());
        assert!(unconfirmed(&flagged, &[right]).is_empty());
    }
}
