//! What `vendetta skill import` and `mcp import` take from the owner's
//! harnesses: each skill once however many harnesses list it, and which
//! folders may go once the library holds a copy.

use crate::discover::valid_name;
use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// A skill to import: where it really is, and every harness entry that
/// resolves to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub description: String,
    /// The folder it resolves to.
    pub real: PathBuf,
    /// `(harness, entry)`: each entry a harness lists, often a link.
    pub entries: Vec<(String, PathBuf)>,
}

/// The skills `results` (`tools_harness_import` with `op: "list"`:
/// `{HARNESS: {skills: [{name, description, path, real_path}]} | {error}}`)
/// and the folder `agents` hold, one each by real path. A name two different
/// folders hold is reported in the second return, not imported: the first
/// found is taken, or the one `from` names (a harness, or `agents`).
pub fn found(results: &Value, agents: &Path, from: Option<&str>) -> (Vec<Found>, Vec<String>) {
    let mut found: Vec<Found> = Vec::new();
    let mut clashes = Vec::new();
    let mut take = |name: &str, description: &str, harness: &str, entry: PathBuf, real: PathBuf| {
        if !valid_name(name) {
            return;
        }
        if let Some(same) = found.iter_mut().find(|skill| skill.real == real) {
            if same.name == name {
                same.entries.push((harness.to_owned(), entry));
            } else {
                clashes.push(format!(
                    "{} and {name} are the same folder, {}: import {} and remove the other by hand",
                    same.name,
                    real.display(),
                    same.name
                ));
            }
            return;
        }
        if let Some(at) = found.iter().position(|skill| skill.name == name) {
            let other = &found[at];
            let (kept, left) = if from == Some(harness) {
                (real.clone(), other.real.clone())
            } else {
                (other.real.clone(), real.clone())
            };
            clashes.push(format!(
                "{name} is in {} and in {}: importing {}; `--from` names the source to take instead",
                other.real.display(),
                real.display(),
                kept.display()
            ));
            let _ = left;
            if from == Some(harness) {
                found[at] = Found {
                    name: name.to_owned(),
                    description: description.to_owned(),
                    real,
                    entries: vec![(harness.to_owned(), entry)],
                };
            }
            return;
        }
        found.push(Found {
            name: name.to_owned(),
            description: description.to_owned(),
            real,
            entries: vec![(harness.to_owned(), entry)],
        });
    };
    for (harness, reply) in results.as_object().into_iter().flatten() {
        for skill in reply["skills"].as_array().into_iter().flatten() {
            let (Some(name), Some(path)) = (skill["name"].as_str(), skill["path"].as_str()) else {
                continue;
            };
            let real = skill["real_path"].as_str().unwrap_or(path);
            take(
                name,
                skill["description"].as_str().unwrap_or_default(),
                harness,
                PathBuf::from(path),
                PathBuf::from(real),
            );
        }
    }
    // `~/.agents/skills` is read by Vendetta alone, never by a harness plugin.
    for entry in std::fs::read_dir(agents).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if let Ok(real) = path.canonicalize()
            && real.join("SKILL.md").is_file()
        {
            take(name, "", "agents", path.clone(), real);
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    (found, clashes)
}

/// A server some harness holds that can be taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundServer {
    pub name: String,
    pub url: String,
    pub headers: std::collections::BTreeMap<String, String>,
    pub who: Vec<String>,
}

/// The servers in `results` (`tools_harness_import` with `op: "list"`) that
/// are `importable`, one per name; a name two harnesses hold at different
/// URLs, one a harness cannot give (`blocked`, `not_importable`), or one not
/// among `names` (when any) is left out, with a note saying why.
pub fn servers(results: &Value, names: &[String]) -> (Vec<FoundServer>, Vec<(String, String)>) {
    let mut found: Vec<FoundServer> = Vec::new();
    let mut notes = Vec::new();
    for (harness, reply) in results.as_object().into_iter().flatten() {
        for server in reply["servers"].as_array().into_iter().flatten() {
            let Some(name) = server["name"].as_str() else {
                continue;
            };
            if !names.is_empty() && !names.iter().any(|wanted| wanted == name) {
                continue;
            }
            match server["state"].as_str() {
                Some("importable") => {
                    let url = server["url"].as_str().unwrap_or_default().to_owned();
                    let headers = server["headers"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                        .collect();
                    match found.iter_mut().find(|held| held.name == name) {
                        Some(held) if held.url == url && held.headers == headers => {
                            held.who.push(harness.clone());
                        }
                        Some(_) => notes.push((
                            name.to_owned(),
                            format!("{harness} holds a different {name} than another harness"),
                        )),
                        None => found.push(FoundServer {
                            name: name.to_owned(),
                            url,
                            headers,
                            who: vec![harness.clone()],
                        }),
                    }
                }
                Some("blocked") => notes.push((
                    name.to_owned(),
                    format!(
                        "{harness}: {}",
                        server["hint"].as_str().unwrap_or("a header holds a secret")
                    ),
                )),
                _ => notes.push((
                    name.to_owned(),
                    format!("{harness}: it runs a process, which Vendetta does not run; add its URL with `vendetta mcp add`"),
                )),
            }
        }
    }
    // A name left out for a clash is not imported at all.
    for (name, _) in &notes {
        found.retain(|held| &held.name != name);
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    (found, notes)
}

/// The skills folders of the owner's harnesses under `home`, where an
/// imported folder may be removed.
pub fn scanned(home: &Path, config: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".agents/skills"),
        home.join(".claude/skills"),
        home.join(".codex/skills"),
        config.join("opencode/skills"),
    ]
}

/// Every folder a harness reads skills from: the ones `scanned` names and omp's.
pub fn harness_skills(home: &Path, config: &Path) -> Vec<PathBuf> {
    let mut folders = scanned(home, config);
    folders.push(home.join(".omp/agent/skills"));
    folders
}

/// A live skill is the owner's own folder, read where it is: never one a
/// harness scans (its files are the harness's, and import takes them), by
/// resolved path, so a link into one counts.
pub fn refuse_harness_folder(folder: &Path, home: &Path, config: &Path) -> Result<()> {
    let real = folder.canonicalize()?;
    for root in harness_skills(home, config) {
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        if real.starts_with(&root) {
            bail!(
                "{} is in {}, a folder a harness scans: `vendetta skill import` takes it into the library",
                real.display(),
                root.display()
            );
        }
    }
    Ok(())
}

/// The work tree `path` lies in (a folder with a `.git` at or above it), by
/// its real place.
pub fn git_checkout(path: &Path) -> Option<PathBuf> {
    let real = path.canonicalize().ok()?;
    real.ancestors()
        .find(|folder| folder.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Whether removing `folder` is allowed: it lies inside one of `roots`,
/// compared by real paths (a root may be a link into a dotfiles checkout),
/// a folder in one of them, not one of them, and in no git work tree. Never
/// a link's target outside them, such as a repository checkout: only the
/// link goes.
pub fn removable(folder: &Path, roots: &[PathBuf]) -> Result<PathBuf> {
    let real = folder.canonicalize()?;
    for root in roots {
        let Ok(root) = root.canonicalize() else {
            continue;
        };
        if real.starts_with(&root) && real != root {
            if let Some(checkout) = git_checkout(&real) {
                bail!(
                    "{} is in a git checkout ({}): move or remove it there yourself",
                    real.display(),
                    checkout.display()
                );
            }
            return Ok(real);
        }
    }
    bail!(
        "{} is outside the harnesses' skills folders: Vendetta leaves it where it is",
        real.display()
    )
}

/// Whether `line` holds `path` as a whole path: not the front of a longer name (`git` in `github`).
fn names(line: &str, path: &str) -> bool {
    let name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    line.match_indices(path).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + path.len()..].chars().next();
        !before.is_some_and(name) && !after.is_some_and(name)
    })
}

/// The lines of `text` that name one of `paths` (as written, or with `~` for `home`):
/// `(line number, line, the path it names)`.
pub fn lines_naming(text: &str, paths: &[String], home: &Path) -> Vec<(usize, String, String)> {
    let home = home.display().to_string();
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let named = paths.iter().find(|path| {
            names(line, path.trim_end_matches('/'))
                || path
                    .trim_end_matches('/')
                    .strip_prefix(&home)
                    .is_some_and(|rest| names(line, &format!("~{rest}")))
        });
        if let Some(path) = named {
            found.push((index + 1, line.trim().to_owned(), path.clone()));
        }
    }
    found
}

/// The folder's own name must be the skill's: a skill is removed by name.
pub fn check_name(name: &str, folder: &Path) -> Result<()> {
    ensure!(valid_name(name), "{name} is not a skill name");
    ensure!(
        folder.join("SKILL.md").is_file(),
        "{} holds no skill",
        folder.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn skill(folder: &Path, name: &str) -> PathBuf {
        let path = folder.join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("SKILL.md"), format!("---\nname: {name}\n---\n")).unwrap();
        path
    }

    #[test]
    fn a_skill_linked_into_several_harnesses_is_one_import() {
        let home = tempfile::tempdir().unwrap();
        let agents = home.path().join(".agents/skills");
        let real = skill(&agents, "pass");
        let claude = home.path().join(".claude/skills");
        let codex = home.path().join(".codex/skills");
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::create_dir_all(&codex).unwrap();
        std::os::unix::fs::symlink(&real, claude.join("pass")).unwrap();
        std::os::unix::fs::symlink(&real, codex.join("pass")).unwrap();
        let own = skill(&claude, "mine");
        let results = json!({
            "claude": {"skills": [
                {"name": "pass", "path": claude.join("pass"), "real_path": real},
                {"name": "mine", "path": own, "real_path": own},
            ]},
            "codex": {"skills": [{"name": "pass", "path": codex.join("pass"), "real_path": real}]},
            "omp": {"error": "not running"},
        });
        let (found, clashes) = found(&results, &agents, None);
        assert!(clashes.is_empty(), "{clashes:?}");
        assert_eq!(found.len(), 2);
        let pass = found.iter().find(|skill| skill.name == "pass").unwrap();
        // Claude's, Codex's and the agents folder's entries, one folder.
        let mut who: Vec<&str> = pass
            .entries
            .iter()
            .map(|(harness, _)| harness.as_str())
            .collect();
        who.sort();
        assert_eq!(who, ["agents", "claude", "codex"]);
        assert_eq!(pass.real, real.canonicalize().unwrap_or(real.clone()));
    }

    #[test]
    fn nothing_in_a_git_checkout_is_removed_even_through_a_linked_skills_folder() {
        let home = tempfile::tempdir().unwrap();
        // ~/.agents is a link into a dotfiles checkout.
        let dotfiles = home.path().join("dotfiles");
        std::fs::create_dir_all(dotfiles.join(".git")).unwrap();
        let real = skill(&dotfiles.join(".agents/skills"), "pass");
        std::os::unix::fs::symlink(dotfiles.join(".agents"), home.path().join(".agents")).unwrap();
        let roots = scanned(home.path(), &home.path().join(".config"));
        let refused = removable(&home.path().join(".agents/skills/pass"), &roots).unwrap_err();
        let text = format!("{refused:#}");
        assert!(
            text.contains("in a git checkout") && text.contains("move or remove it there yourself"),
            "{text}"
        );
        assert!(real.join("SKILL.md").is_file());
        // The same folder in no checkout is removable.
        let plain = skill(&home.path().join(".claude/skills"), "mine");
        assert!(removable(&plain, &roots).is_ok());
    }

    #[test]
    fn the_lines_that_name_a_moved_skill_are_found_by_either_spelling() {
        let text = "Use ~/.agents/skills/pass for secrets\nnothing here\nSee /home/a/.agents/skills/pass/SKILL.md\nunrelated ~/.agents/skills/other";
        let moved = vec!["/home/a/.agents/skills/pass".to_owned()];
        let lines = lines_naming(text, &moved, Path::new("/home/a"));
        assert_eq!(lines.iter().map(|line| line.0).collect::<Vec<_>>(), [1, 3]);
        assert!(lines_naming(text, &[], Path::new("/home/a")).is_empty());
    }

    #[test]
    fn a_path_is_named_whole_not_as_the_front_of_a_longer_one() {
        let text = "~/.agents/skills/github is here\n~/.agents/skills/git, and ~/.agents/skills/git/SKILL.md";
        let moved = vec!["/home/a/.agents/skills/git/".to_owned()];
        let lines = lines_naming(text, &moved, Path::new("/home/a"));
        assert_eq!(lines.iter().map(|line| line.0).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn servers_are_taken_once_and_a_clash_or_a_secret_is_left_out() {
        let results = json!({
            "claude": {"servers": [
                {"name": "a", "state": "importable", "url": "https://a.test/mcp"},
                {"name": "b", "state": "importable", "url": "https://b.test/mcp"},
                {"name": "c", "state": "blocked", "hint": "save it"},
                {"name": "d", "state": "not_importable"},
            ]},
            "codex": {"servers": [
                {"name": "a", "state": "importable", "url": "https://a.test/mcp"},
                {"name": "b", "state": "importable", "url": "https://other.test/mcp"},
            ]},
        });
        let (found, notes) = servers(&results, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "a");
        assert_eq!(found[0].who, ["claude", "codex"]);
        let mut named: Vec<&str> = notes.iter().map(|(name, _)| name.as_str()).collect();
        named.sort();
        assert_eq!(named, ["b", "c", "d"], "{notes:?}");
        let (only, _) = servers(&results, &["a".to_owned()]);
        assert_eq!(only.len(), 1);
    }

    #[test]
    fn a_name_two_folders_hold_is_not_imported_twice() {
        let home = tempfile::tempdir().unwrap();
        let (one, two) = (
            skill(&home.path().join("a"), "x"),
            skill(&home.path().join("b"), "x"),
        );
        let results = json!({
            "claude": {"skills": [{"name": "x", "path": one, "real_path": one}]},
            "codex": {"skills": [{"name": "x", "path": two, "real_path": two}]},
        });
        let (found, clashes) = found(&results, &home.path().join("none"), None);
        assert_eq!(found.len(), 1);
        assert_eq!(clashes.len(), 1);
        assert_eq!(found[0].real, one, "the first found is taken");
        // `--from` takes another's.
        let (found, _) = super::found(&results, &home.path().join("none"), Some("codex"));
        assert_eq!(found[0].real, two);
    }

    #[test]
    fn a_live_skill_is_never_a_folder_a_harness_scans() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        for root in [
            ".agents/skills",
            ".claude/skills",
            ".codex/skills",
            ".omp/agent/skills",
            ".config/opencode/skills",
        ] {
            let folder = home.path().join(root).join("mine");
            std::fs::create_dir_all(&folder).unwrap();
            assert!(
                refuse_harness_folder(&folder, home.path(), &config).is_err(),
                "{root}"
            );
        }
        // A link from elsewhere into one is the same folder.
        let own = home.path().join("mine");
        std::fs::create_dir_all(&own).unwrap();
        let link = home.path().join("link");
        std::os::unix::fs::symlink(home.path().join(".claude/skills/mine"), &link).unwrap();
        assert!(refuse_harness_folder(&link, home.path(), &config).is_err());
        assert!(refuse_harness_folder(&own, home.path(), &config).is_ok());
    }

    #[test]
    fn only_a_folder_inside_a_skills_folder_may_be_removed() {
        let home = tempfile::tempdir().unwrap();
        let roots = scanned(home.path(), &home.path().join(".config"));
        let inside = skill(&home.path().join(".agents/skills"), "pass");
        assert!(removable(&inside, &roots).is_ok());
        // A repository checkout a link points at stays.
        let checkout = skill(&home.path().join("repo/skills"), "pass");
        assert!(removable(&checkout, &roots).is_err());
        // A link inside a skills folder resolves to the checkout: refused too.
        std::fs::create_dir_all(home.path().join(".claude/skills")).unwrap();
        let link = home.path().join(".claude/skills/pass");
        std::os::unix::fs::symlink(&checkout, &link).unwrap();
        assert!(removable(&link, &roots).is_err());
        // The skills folder itself is never removed.
        assert!(removable(&home.path().join(".agents/skills"), &roots).is_err());
    }
}
