//! Where a plugin comes from: `OWNER/REPO[/SUBDIR]` on GitHub,
//! `HOST/OWNER/REPO[/SUBDIR]` on any forge, or any git URL or local path,
//! with `//SUBDIR` after it. Fetching one is `plugins::install`'s.

use crate::project_identity::{user_info, without_login};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Source {
    /// As the owner gave it, which `update` fetches again.
    pub text: String,
    /// What git clones.
    pub url: String,
    /// The plugin's folder in the repository.
    #[serde(default)]
    pub subdir: Option<String>,
    /// A branch or tag; the default branch when none.
    #[serde(default, rename = "ref")]
    pub git_ref: Option<String>,
}

/// The scheme of a URL git clones, in any case, and what follows its `://`.
fn scheme(text: &str) -> Option<(String, &str)> {
    let (scheme, rest) = text.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    ["https", "http", "ssh", "git", "file"]
        .contains(&scheme.as_str())
        .then_some((scheme, rest))
}

/// `text`, which is refused, as its error names it: no login, nor what may
/// be one before an `@` where there is no scheme.
fn refused(text: &str) -> String {
    match text.rsplit_once('@') {
        Some((_, rest)) if !text.contains("://") => format!("…@{rest}"),
        _ => without_login(text),
    }
}

/// `git@host:path`.
fn scp_like(text: &str) -> bool {
    text.split_once(':').is_some_and(|(user_host, _)| {
        user_host.contains('@') && !user_host.contains('/') && scheme(text).is_none()
    })
}

/// A relative path that stays inside its folder: no `..`, no leading `/`.
pub fn inside(path: &str) -> bool {
    let path = path.strip_prefix("./").unwrap_or(path);
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\0')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn checked_subdir(subdir: &str) -> Result<Option<String>> {
    let subdir = subdir.trim_matches('/');
    if subdir.is_empty() {
        return Ok(None);
    }
    ensure!(
        inside(subdir),
        "{}: a folder in the repository",
        refused(subdir)
    );
    Ok(Some(subdir.to_owned()))
}

impl Source {
    pub fn parse(text: &str, git_ref: Option<&str>) -> Result<Self> {
        let text = text.trim();
        ensure!(
            !text.is_empty() && text.len() <= 2000 && !text.chars().any(char::is_control),
            "Name a plugin's repository, such as OWNER/REPO"
        );
        ensure!(
            !text.starts_with('-'),
            "{}: not a repository",
            refused(text)
        );
        if let Some(git_ref) = git_ref {
            ensure!(
                !git_ref.is_empty()
                    && !git_ref.starts_with('-')
                    && !git_ref.chars().any(|c| c.is_control() || c == ' '),
                "--ref: a branch or tag"
            );
        }
        let git_ref = git_ref.map(str::to_owned);
        // A URL or path, with `//SUBDIR` after it.
        let local = text.starts_with('/') || text.starts_with("./") || text.starts_with("~/");
        let scheme = scheme(text);
        if scheme.is_some() || scp_like(text) || local {
            // Its folder is after its user info, whatever a password holds.
            let start = scheme.as_ref().map_or(0, |(_, rest)| {
                text.len() - rest.len() + user_info(rest).map_or(0, |at| at + 1)
            });
            let (url, subdir) = match text[start..].find("//") {
                Some(at) => (
                    &text[..start + at],
                    checked_subdir(&text[start + at + 2..])?,
                ),
                None => (text, None),
            };
            let url = if local {
                let path = match url.strip_prefix("~/") {
                    Some(rest) => std::path::PathBuf::from(
                        vendetta_protocol_rt::dirs::var_os("HOME").context("No HOME")?,
                    )
                    .join(rest),
                    None => std::path::absolute(url)?,
                };
                format!("file://{}", path.display())
            } else if let Some((scheme, _)) = scheme {
                // Git takes a scheme in lower case alone.
                format!("{scheme}{}", &url[scheme.len()..])
            } else {
                url.to_owned()
            };
            return Ok(Self {
                text: text.to_owned(),
                url,
                subdir,
                git_ref,
            });
        }
        let parts: Vec<&str> = text.split('/').collect();
        ensure!(
            parts.iter().all(|part| !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
                && *part != "."
                && *part != ".."),
            "{}: OWNER/REPO, HOST/OWNER/REPO, or a git URL",
            refused(text)
        );
        let host = parts[0].contains(['.', ':']);
        let (host, rest) = if host {
            (parts[0], &parts[1..])
        } else {
            ("github.com", &parts[..])
        };
        ensure!(
            rest.len() >= 2,
            "{}: OWNER/REPO, HOST/OWNER/REPO, or a git URL",
            refused(text)
        );
        let repo = rest[1].strip_suffix(".git").unwrap_or(rest[1]);
        Ok(Self {
            text: text.to_owned(),
            url: format!("https://{host}/{}/{repo}.git", rest[0]),
            subdir: checked_subdir(&rest[2..].join("/"))?,
            git_ref,
        })
    }

    /// As the owner gave it, to say where something comes from: no login.
    pub fn shown(&self) -> String {
        without_login(&self.text)
    }

    /// Whether `other` is the same repository, whatever login each names it with.
    pub fn same_repository(&self, other: &Self) -> bool {
        without_login(&self.url) == without_login(&other.url)
    }

    /// The plugin's folder in a clone at `checkout`.
    pub fn folder(&self, checkout: &std::path::Path) -> std::path::PathBuf {
        match &self.subdir {
            Some(subdir) => checkout.join(subdir),
            None => checkout.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Source {
        Source::parse(text, None).unwrap()
    }

    #[test]
    fn short_forms_name_github_or_a_forge_and_a_folder() {
        let github = parse("me/notes");
        assert_eq!(github.url, "https://github.com/me/notes.git");
        assert_eq!(github.subdir, None);
        let forge = parse("git.example.com/me/tools/plugins/notes");
        assert_eq!(forge.url, "https://git.example.com/me/tools.git");
        assert_eq!(forge.subdir.as_deref(), Some("plugins/notes"));
        assert_eq!(parse("me/notes.git").url, "https://github.com/me/notes.git");
    }

    #[test]
    fn urls_and_paths_take_a_folder_after_two_slashes() {
        let url = parse("https://git.example.com/me/tools.git//plugins/notes");
        assert_eq!(url.url, "https://git.example.com/me/tools.git");
        assert_eq!(url.subdir.as_deref(), Some("plugins/notes"));
        let scp = parse("git@example.com:me/notes.git");
        assert_eq!(scp.url, "git@example.com:me/notes.git");
        let local = parse("/srv/notes");
        assert_eq!(local.url, "file:///srv/notes");
    }

    #[test]
    fn a_source_is_shown_and_its_errors_said_without_user_info() {
        let source = parse("https://me:pw@127.0.0.1:1/me/notes//docs");
        assert_eq!(source.url, "https://me:pw@127.0.0.1:1/me/notes");
        assert_eq!(source.shown(), "https://127.0.0.1:1/me/notes//docs");
        // Nothing listens there.
        let staging = tempfile::tempdir().unwrap();
        let error = crate::install::fetch::stage(&source, staging.path(), false)
            .err()
            .unwrap();
        let error = format!("{error:#}");
        assert!(error.contains("https://127.0.0.1:1/me/notes"), "{error}");
        assert!(!error.contains("me:pw"), "{error}");
    }

    #[test]
    fn a_refused_source_is_named_without_its_user_info() {
        for (bad, named) in [
            (
                "ftp://me:invented-pw@h.dev/o/r",
                "ftp://h.dev/o/r: OWNER/REPO",
            ),
            (
                "git+ssh://me:invented-pw@h.dev/o/r",
                "git+ssh://me@h.dev/o/r: ",
            ),
            ("me:invented-pw@h.dev/o/r", "…@h.dev/o/r: OWNER/REPO"),
            (
                "-u=https://me:invented-pw@h.dev/o/r",
                "-u=https://h.dev/o/r: not",
            ),
            (
                "https://h.dev/o//../https://me:invented-pw@h.dev",
                "../https://h.dev: a",
            ),
        ] {
            let error = Source::parse(bad, None).unwrap_err().to_string();
            assert!(error.starts_with(named), "{error}");
            assert!(!error.contains("invented-pw"), "{error}");
        }
    }

    #[test]
    fn a_urls_scheme_is_read_in_any_case_and_its_user_info_holds_no_folder() {
        let source = parse("HTTPS://me:pw@h.dev/o/r//docs");
        assert_eq!(source.url, "https://me:pw@h.dev/o/r");
        assert_eq!(source.subdir.as_deref(), Some("docs"));
        assert_eq!(source.shown(), "HTTPS://h.dev/o/r//docs");
        let source = parse("https://me:a//b@h.dev/o/r//docs");
        assert_eq!(source.url, "https://me:a//b@h.dev/o/r");
        assert_eq!(source.subdir.as_deref(), Some("docs"));
        assert!(source.same_repository(&parse("https://h.dev/o/r")));
        assert!(!source.same_repository(&parse("https://h.dev/o/other")));
    }

    #[test]
    fn a_source_is_refused_for_what_leaves_its_repository() {
        for bad in [
            "me",
            "me/../x",
            "--upload-pack=x/y",
            "https://h/r//../x",
            "",
        ] {
            assert!(Source::parse(bad, None).is_err(), "{bad}");
        }
        assert!(Source::parse("me/notes", Some("--evil")).is_err());
    }
}
