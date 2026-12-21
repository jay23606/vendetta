//! What `vendetta skill import` and `mcp import` take from the owner's
//! harnesses: each skill once however many harnesses list it, and which
//! folders may go once the library holds a copy.

use crate::discover::valid_name;
use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// One folder a skill name is held in: where it really is, and every harness
/// entry that resolves to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The folder it resolves to.
    pub real: PathBuf,
    /// `(harness, entry)`: each entry a harness lists, often a link.
    pub entries: Vec<(String, PathBuf)>,
}

/// A skill name the harnesses and `~/.agents/skills` hold, in each folder that
/// holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub description: String,
    pub copies: Vec<Place>,
}

/// The skills `results` (`tools_harness_import` with `op: "list"`:
/// `{HARNESS: {skills: [{name, description, path, real_path}]} | {error}}`)
/// and the folder `agents` hold: each name once, with every folder that holds
/// it (a folder several harnesses link is one copy). Whether copies of a name
/// differ is [`plan`]'s to say, from their content. A folder two names point
/// at is reported in the second return, not imported.
pub fn found(results: &Value, agents: &Path) -> (Vec<Found>, Vec<String>) {
    let mut found: Vec<Found> = Vec::new();
    let mut clashes = Vec::new();
    let mut take = |name: &str, description: &str, harness: &str, entry: PathBuf, real: PathBuf| {
        if !valid_name(name) {
            return;
        }
        if let Some((same, copy)) = found.iter_mut().find_map(|skill| {
            let at = skill.copies.iter().position(|copy| copy.real == real)?;
            Some((skill.name.clone(), &mut skill.copies[at]))
        }) {
            if same == name {
                copy.entries.push((harness.to_owned(), entry));
            } else {
                clashes.push(format!(
                    "{same} and {name} are the same folder, {}: import {same} and remove the other by hand",
                    real.display()
                ));
            }
            return;
        }
        let copy = Place {
            real,
            entries: vec![(harness.to_owned(), entry)],
        };
        match found.iter_mut().find(|skill| skill.name == name) {
            Some(skill) => skill.copies.push(copy),
            None => found.push(Found {
                name: name.to_owned(),
                description: description.to_owned(),
                copies: vec![copy],
            }),
        }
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

/// What importing one name does, from the content of each copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The copy the library takes; none when it already holds the name.
    pub chosen: Option<usize>,
    /// Every other copy, with whether it is the same as the one the library
    /// holds or takes: each goes from its harness, the owner confirming.
    pub others: Vec<(usize, bool)>,
}

/// `skill`'s copies against their content `hashes` (one per copy) and the
/// library's hash of the name when it holds one. Copies that differ are
/// refused unless `from` (a harness or `agents`) names the one to take. A name
/// the library holds copies nothing, and `from` is refused.
pub fn plan(
    skill: &Found,
    hashes: &[String],
    library: Option<&str>,
    from: Option<&str>,
) -> std::result::Result<Plan, String> {
    let name = &skill.name;
    if let Some(harness) = from
        && !SOURCES.contains(&harness)
    {
        return Err(format!(
            "{harness} is no source: `--from` takes {}",
            SOURCES.join(", ")
        ));
    }
    if let Some(held) = library {
        if from.is_some() {
            return Err(format!(
                "{name} is already in the library, which is the copy: `--from` takes a copy into it, and none is taken"
            ));
        }
        return Ok(Plan {
            chosen: None,
            others: hashes
                .iter()
                .enumerate()
                .map(|(at, hash)| (at, hash == held))
                .collect(),
        });
    }
    let mut distinct: Vec<&String> = hashes.iter().collect();
    distinct.sort();
    distinct.dedup();
    let held_by = |harness: &str| {
        skill
            .copies
            .iter()
            .position(|copy| copy.entries.iter().any(|(who, _)| who == harness))
    };
    let chosen = if distinct.len() > 1 {
        let places = skill
            .copies
            .iter()
            .map(|copy| copy.real.display().to_string())
            .collect::<Vec<_>>()
            .join(" and ");
        match from {
            None => {
                return Err(format!(
                    "{name} differs between {places}: `--from` names the harness whose copy to import"
                ));
            }
            Some(harness) => held_by(harness).ok_or_else(|| {
                format!("{name} differs between {places}, and {harness} holds none of them")
            })?,
        }
    } else {
        match from {
            None => 0,
            Some(harness) => held_by(harness).ok_or_else(|| {
                format!("{harness} holds no copy of {name}: `--from` names one that does")
            })?,
        }
    };
    Ok(Plan {
        chosen: Some(chosen),
        others: hashes
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != chosen)
            .map(|(at, hash)| (at, *hash == hashes[chosen]))
            .collect(),
    })
}

/// What `--from` names: the harnesses, and `~/.agents/skills`.
pub const SOURCES: [&str; 6] = ["claude", "codex", "omp", "opencode", "agy", "agents"];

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

/// The owner's home and config folders: an empty `XDG_CONFIG_HOME` is unset.
/// Under `VENDETTA_TEST_HARNESS_HOME` both are the test's, as the harness plugins' are.
pub fn homes() -> Result<(PathBuf, PathBuf)> {
    if let Some(home) = vendetta_protocol::test_harness_home() {
        let config = home.join(".config");
        return Ok((home, config));
    }
    let home = PathBuf::from(
        vendetta_protocol_rt::dirs::var_os("HOME").ok_or_else(|| anyhow::anyhow!("No HOME"))?,
    );
    let config = vendetta_protocol_rt::dirs::var_os("XDG_CONFIG_HOME")
        .filter(|folder| !folder.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    Ok((home, config))
}

/// Every folder a harness reads skills from: the ones `scanned` names, omp's,
/// and where the harnesses' own variables move them.
pub fn harness_skills(home: &Path, config: &Path) -> Vec<PathBuf> {
    // A test's home holds every folder: the harnesses' variables name the owner's.
    if vendetta_protocol::test_harness_home().is_some() {
        return harness_skills_in(home, config, &|_| None);
    }
    harness_skills_in(home, config, &vendetta_protocol_rt::dirs::var_os)
}

/// [`harness_skills`], reading each variable through `env`.
pub fn harness_skills_in(
    home: &Path,
    config: &Path,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<PathBuf> {
    let mut folders = scanned(home, config);
    folders.push(home.join(".omp/agent/skills"));
    for variable in [
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "PI_CODING_AGENT_DIR",
        "OPENCODE_CONFIG_DIR",
    ] {
        if let Some(folder) = env(variable).filter(|folder| !folder.is_empty()) {
            folders.push(PathBuf::from(folder).join("skills"));
        }
    }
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
    /// The child of `a_test_home_replaces_the_real_home_for_every_import_path`.
    #[test]
    fn child_homes() {
        if std::env::var_os("VENDETTA_TEST_HOMES_CHILD").is_none() {
            return;
        }
        let (home, config) = super::homes().unwrap();
        let scanned = super::scanned(&home, &config);
        let all = super::harness_skills(&home, &config);
        println!("HOMES {}", home.display());
        println!("CONFIG {}", config.display());
        println!("SCANNED {}", scanned.len());
        println!(
            "ALL {}",
            all.iter()
                .map(|f| f.display().to_string())
                .collect::<Vec<_>>()
                .join(" ")
        );
    }

    #[test]
    fn a_test_home_replaces_the_real_home_for_every_import_path() {
        let fake = tempfile::tempdir().unwrap();
        let test = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "import::tests::child_homes",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("VENDETTA_TEST_HOMES_CHILD", "1")
            .env("VENDETTA_TEST_DIRS", "inherit")
            .env("HOME", fake.path())
            .env("XDG_CONFIG_HOME", fake.path().join("cfg"))
            .env("CLAUDE_CONFIG_DIR", fake.path().join("claude"))
            .env("CODEX_HOME", fake.path().join("codex"))
            .env("VENDETTA_TEST_HARNESS_HOME", test.path())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let line = |key: &str| {
            text.lines()
                .find_map(|line| {
                    line.split_once(&format!("{key} "))
                        .map(|(_, rest)| rest.to_owned())
                })
                .unwrap_or_else(|| panic!("no {key}: {text}"))
        };
        assert_eq!(line("HOMES"), test.path().display().to_string());
        assert_eq!(
            line("CONFIG"),
            test.path().join(".config").display().to_string()
        );
        let all = line("ALL");
        assert!(all.contains(&test.path().join(".agents/skills").display().to_string()));
        assert!(
            !all.contains(&fake.path().display().to_string()),
            "a folder of the real home is read: {all}"
        );
    }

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
        let (found, clashes) = found(&results, &agents);
        assert!(clashes.is_empty(), "{clashes:?}");
        assert_eq!(found.len(), 2);
        let pass = found.iter().find(|skill| skill.name == "pass").unwrap();
        // Claude's, Codex's and the agents folder's entries, one folder.
        assert_eq!(pass.copies.len(), 1);
        let mut who: Vec<&str> = pass.copies[0]
            .entries
            .iter()
            .map(|(harness, _)| harness.as_str())
            .collect();
        who.sort();
        assert_eq!(who, ["agents", "claude", "codex"]);
        assert_eq!(
            pass.copies[0].real,
            real.canonicalize().unwrap_or(real.clone())
        );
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
    fn copies_that_differ_are_refused_unless_from_names_one() {
        let home = tempfile::tempdir().unwrap();
        let (one, two) = (
            skill(&home.path().join("a"), "x"),
            skill(&home.path().join("b"), "x"),
        );
        let results = json!({
            "claude": {"skills": [{"name": "x", "path": one, "real_path": one}]},
            "codex": {"skills": [{"name": "x", "path": two, "real_path": two}]},
        });
        let (found, clashes) = found(&results, &home.path().join("none"));
        assert!(clashes.is_empty());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].copies.len(), 2);
        let hashes = ["h1".to_owned(), "h2".to_owned()];
        // Differing copies: refused without `--from`, or when it names a harness with none.
        let refused = plan(&found[0], &hashes, None, None).unwrap_err();
        assert!(
            refused.contains("differs") && refused.contains("--from"),
            "{refused}"
        );
        assert!(plan(&found[0], &hashes, None, Some("omp")).is_err());
        // `--from` takes that harness's; the other is listed as differing.
        let taken = plan(&found[0], &hashes, None, Some("codex")).unwrap();
        assert_eq!(taken.chosen, Some(1));
        assert_eq!(taken.others, [(0, false)]);
        // Identical copies are one import; the other is listed as the same.
        let same = ["h".to_owned(), "h".to_owned()];
        let one_import = plan(&found[0], &same, None, None).unwrap();
        assert_eq!(one_import.chosen, Some(0));
        assert_eq!(one_import.others, [(1, true)]);
        // `--from` for a harness that holds none, or one that does not exist, is refused.
        assert!(
            plan(&found[0], &same, None, Some("omp"))
                .unwrap_err()
                .contains("holds no copy")
        );
        assert!(
            plan(&found[0], &same, None, Some("claud"))
                .unwrap_err()
                .contains("no source")
        );
        assert_eq!(
            plan(&found[0], &same, None, Some("codex")).unwrap().chosen,
            Some(1)
        );
    }

    #[test]
    fn a_name_the_library_holds_copies_nothing_and_refuses_from() {
        let home = tempfile::tempdir().unwrap();
        let (one, two) = (
            skill(&home.path().join("a"), "x"),
            skill(&home.path().join("b"), "x"),
        );
        let results = json!({
            "claude": {"skills": [{"name": "x", "path": one, "real_path": one}]},
            "codex": {"skills": [{"name": "x", "path": two, "real_path": two}]},
        });
        let (found, _) = found(&results, &home.path().join("none"));
        let hashes = ["held".to_owned(), "other".to_owned()];
        let kept = plan(&found[0], &hashes, Some("held"), None).unwrap();
        assert_eq!(kept.chosen, None);
        assert_eq!(kept.others, [(0, true), (1, false)]);
        let refused = plan(&found[0], &hashes, Some("held"), Some("codex")).unwrap_err();
        assert!(refused.contains("already in the library"), "{refused}");
    }

    #[test]
    fn the_harnesses_own_variables_move_the_folders_they_scan() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        let env = |name: &str| -> Option<std::ffi::OsString> {
            match name {
                "CLAUDE_CONFIG_DIR" => Some("/c/claude".into()),
                "CODEX_HOME" => Some("/c/codex".into()),
                "PI_CODING_AGENT_DIR" => Some("/c/omp".into()),
                "OPENCODE_CONFIG_DIR" => Some("/c/opencode".into()),
                _ => Some("".into()),
            }
        };
        let folders = harness_skills_in(home.path(), &config, &env);
        for moved in ["claude", "codex", "omp", "opencode"] {
            assert!(
                folders.contains(&PathBuf::from(format!("/c/{moved}/skills"))),
                "{moved}"
            );
        }
        // An empty variable is unset.
        assert_eq!(
            harness_skills_in(home.path(), &config, &|_| Some("".into())).len(),
            5
        );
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
