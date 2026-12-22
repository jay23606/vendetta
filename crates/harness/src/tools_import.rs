//! What every harness's `tools_import` shares: the skills in a folder, an
//! MCP server's entry read as the library takes it, and the removal of a
//! skill. The config formats stay each harness's own.

use crate::wire::{ImportServer, ImportSkill, ImportState, Skipped};
use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// A test's own home for where the harnesses keep their skills and servers
/// (`tools_register`, `tools_import`), from `VENDETTA_TEST_HARNESS_HOME`:
/// every harness's folders for those two calls are then under it, whatever
/// else names them. Hooks, transcripts and logins never read it.
pub fn test_home() -> Option<PathBuf> {
    vendetta_protocol::test_harness_home()
}

/// Whether `entry` is a target's folder as Vendetta registers it:
/// `…/tools/TARGET/shared`, or `…/vendetta-tools/shared` in a container.
pub fn registered_folder(entry: &str) -> bool {
    let path = Path::new(entry);
    let named = |path: Option<&Path>, name: &str| {
        path.and_then(Path::file_name)
            .is_some_and(|got| got == name)
    };
    named(Some(path), "shared")
        && (named(path.parent().and_then(Path::parent), "tools")
            // A sandbox's or person's container sees its folder here.
            || named(path.parent(), "vendetta-tools"))
}

/// Whether `path` is Vendetta's own native Claude Mod, installed beside the owner's skills
/// (`.claude-plugin/plugin.json` named `vendetta`): none of the owner's.
fn vendettas_mod(path: &Path) -> bool {
    fs::read_to_string(path.join(".claude-plugin/plugin.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|plugin| plugin["name"] == "vendetta")
}

/// The skills of target folder `dir` that the owner has of the same name in
/// `own`, a skills folder of the harness: a check by name for `clashes`,
/// never a source. A link into a registered folder is Vendetta's.
pub fn skill_clashes(dir: &Path, own: &Path) -> Vec<Skipped> {
    let mut clashes: Vec<Skipped> = skills_in(&dir.join("skills"), |_, _| false)
        .into_iter()
        .filter(|skill| {
            let path = own.join(&skill.name);
            path.symlink_metadata().is_ok()
                && !vendettas_mod(&path)
                && !fs::read_link(&path).is_ok_and(|target| {
                    target
                        .parent()
                        .and_then(Path::parent)
                        .is_some_and(|folder| registered_folder(&folder.to_string_lossy()))
                })
        })
        .map(|skill| Skipped {
            why: format!("a skill of that name is already in {}", own.display()),
            name: skill.name,
        })
        .collect();
    clashes.sort_by(|a, b| a.name.cmp(&b.name));
    clashes
}

/// A skill's size is read for no more than this many files.
const MOST_FILES: u64 = 20_000;

/// The skills in `folder`: each subfolder holding a `SKILL.md`, a link to
/// one too. Folders named by `skip` (Vendetta's own links, a harness's
/// built-ins) are not listed.
pub fn skills_in(folder: &Path, skip: impl Fn(&str, &Path) -> bool) -> Vec<ImportSkill> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut skills: Vec<ImportSkill> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let path = entry.path();
            let skill = path.join("SKILL.md");
            if name.starts_with('.') || !skill.is_file() || skip(&name, &path) {
                return None;
            }
            let (files, bytes) = size(&path);
            Some(ImportSkill {
                description: description(&read_head(&skill)?),
                name,
                real_path: fs::canonicalize(&path).ok()?,
                path,
                files,
                bytes,
            })
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// A skill's `SKILL.md` is read up to this many bytes.
const MOST_SKILL_TEXT: u64 = 256 << 10;
/// A skill's folder is read this deep.
const MOST_DEPTH: usize = 16;

/// The files and bytes under `folder`, links followed: at most `MOST_FILES`
/// files and `MOST_DEPTH` levels, and no folder twice, so a link loop ends.
fn size(folder: &Path) -> (u64, u64) {
    let (mut files, mut bytes) = (0, 0);
    let mut seen = std::collections::HashSet::new();
    let mut pending = vec![(folder.to_owned(), 0)];
    while let Some((next, depth)) = pending.pop() {
        if depth > MOST_DEPTH || !fs::canonicalize(&next).is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(metadata) = fs::metadata(entry.path()) else {
                continue;
            };
            if metadata.is_dir() {
                pending.push((entry.path(), depth + 1));
            } else {
                files += 1;
                bytes += metadata.len();
            }
            if files >= MOST_FILES {
                return (files, bytes);
            }
        }
    }
    (files, bytes)
}

/// `path`'s text, up to `MOST_SKILL_TEXT` bytes.
fn read_head(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(MOST_SKILL_TEXT)
        .read_to_end(&mut text)
        .ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// The `description` of a `SKILL.md`'s frontmatter, on one line.
pub fn description(text: &str) -> String {
    let Some(rest) = text.strip_prefix("---\n") else {
        return String::new();
    };
    let front = rest.split("\n---").next().unwrap_or_default();
    let mut lines = front.lines();
    while let Some(line) = lines.next() {
        let Some(value) = line.strip_prefix("description:") else {
            continue;
        };
        let value = value.trim();
        // A block scalar's text is on the lines after it.
        let text = if matches!(value, ">" | "|" | ">-" | "|-") {
            lines
                .by_ref()
                .take_while(|line| line.starts_with(' ') || line.is_empty())
                .map(str::trim)
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            value.trim_matches(|c| c == '"' || c == '\'').to_owned()
        };
        return text.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    String::new()
}

/// What a removal did with one name.
#[derive(Debug, PartialEq, Eq)]
pub enum Removal {
    Removed,
    Missing,
    /// The entry is none of the copies the owner confirmed.
    NotListed,
    /// The entry sits inside a git work tree (its path): the owner's to move.
    Kept(PathBuf),
}

impl Removal {
    /// Files the outcome of `name` in `done`: removed, or skipped with why.
    pub fn record(self, name: &str, done: &mut crate::wire::ImportDone) {
        match self {
            Self::Removed => done.removed.skills.push(name.to_owned()),
            Self::Missing => done.skipped.push(Skipped {
                name: name.to_owned(),
                why: "not found".into(),
            }),
            Self::NotListed => done.skipped.push(Skipped {
                name: name.to_owned(),
                why: "kept: not one of the copies listed".into(),
            }),
            Self::Kept(checkout) => done.skipped.push(Skipped {
                name: name.to_owned(),
                why: format!("kept: in a git checkout ({})", checkout.display()),
            }),
        }
    }
}

/// The git work tree `folder` (a skills folder, itself maybe a link) lies in.
fn work_tree(folder: &Path) -> Option<PathBuf> {
    fs::canonicalize(folder)
        .ok()?
        .ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .map(Path::to_path_buf)
}

/// Takes skill `name` out of `folder` as `remove_skill` does, only when
/// `folder/name` is one of `paths`, the entries the owner confirmed: a copy of
/// the same name that was not listed stays.
pub fn remove_listed(folder: &Path, name: &str, paths: &[PathBuf]) -> Result<Removal> {
    if fs::symlink_metadata(folder.join(name)).is_err() {
        return Ok(Removal::Missing);
    }
    if !paths.iter().any(|path| *path == folder.join(name)) {
        return Ok(Removal::NotListed);
    }
    remove_skill(folder, name)
}

/// Takes skill `name` out of `folder`: its folder, or the link to it, and
/// never what a link points at, which may be another harness's skill or the
/// shared `~/.agents/skills`. Not found is `Missing`, and a name that is a
/// path is refused. An entry (link or folder) that sits inside a git work
/// tree stays (`Kept`): it is the owner's to move there. A link outside a
/// tree that points into one is only a link, and goes. Private: a harness
/// removes only what the owner listed, by path ([`remove_listed`]).
fn remove_skill(folder: &Path, name: &str) -> Result<Removal> {
    anyhow::ensure!(
        !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..",
        "{name} is no skill name"
    );
    let path: PathBuf = folder.join(name);
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return Ok(Removal::Missing);
    };
    if let Some(checkout) = work_tree(folder) {
        return Ok(Removal::Kept(checkout));
    }
    // A folder that is a checkout of its own (`NAME/.git`) is the owner's work, not a copy.
    if metadata.is_dir() && path.join(".git").exists() {
        return Ok(Removal::Kept(path));
    }
    if metadata.file_type().is_symlink() || metadata.is_file() {
        fs::remove_file(&path)
    } else {
        fs::remove_dir_all(&path)
    }
    .with_context(|| format!("remove {}", path.display()))?;
    Ok(Removal::Removed)
}

/// The headers whose values are not credentials, whatever they hold.
const PLAIN_HEADERS: &[&str] = &[
    "accept",
    "content-type",
    "user-agent",
    "mcp-protocol-version",
    "x-mcp-client",
];

/// Whether `value` reads secret references and holds no literal secret: the
/// library's own rule for a header (`vendetta mcp add`).
fn is_reference(value: &str) -> bool {
    vendetta_credentials::header::is_header_reference(value.trim())
}

/// A server of a harness's config that is an HTTP URL with `headers`: the
/// library takes it when no header holds a literal secret or `${VAR}`, and
/// says why when one does, without the value.
pub fn http_server(name: &str, url: &str, headers: BTreeMap<String, String>) -> ImportServer {
    let blocked = headers.iter().find(|(header, value)| {
        let plain = PLAIN_HEADERS.contains(&header.to_ascii_lowercase().as_str());
        let empty = value.trim().is_empty();
        !plain && !empty && !is_reference(value)
    });
    if let Some((header, _)) = blocked {
        return ImportServer {
            name: name.to_owned(),
            state: ImportState::Blocked,
            url: Some(url.to_owned()),
            headers: BTreeMap::new(),
            hint: format!(
                "header {header} holds a literal secret or a variable: save it with `vendetta secret save`, then add the server with `vendetta mcp add {name} URL --header '{header}=…{{REFERENCE}}'`"
            ),
        };
    }
    ImportServer {
        name: name.to_owned(),
        state: ImportState::Importable,
        url: Some(url.to_owned()),
        headers,
        hint: String::new(),
    }
}

/// A server the library cannot take: a stdio program that is no URL wrapper.
pub fn stdio_server(name: &str) -> ImportServer {
    ImportServer {
        name: name.to_owned(),
        state: ImportState::NotImportable,
        url: None,
        headers: BTreeMap::new(),
        hint: "a stdio server: put it behind HTTP and add it with `vendetta mcp add`".into(),
    }
}

/// A stdio entry that is `mcp-remote URL --header …` (alone or through
/// `npx`/`bunx`) as the URL and headers it wraps; `None` for any other.
pub fn mcp_remote(command: &str, args: &[String]) -> Option<(String, BTreeMap<String, String>)> {
    let program = Path::new(command).file_name()?.to_str()?;
    let at = if program == "mcp-remote" {
        0
    } else if matches!(program, "npx" | "bunx" | "pnpx" | "pnpm" | "npm" | "bun") {
        args.iter()
            .position(|arg| arg == "mcp-remote" || arg.starts_with("mcp-remote@"))?
            + 1
    } else {
        return None;
    };
    let rest = args.get(at..)?;
    let mut url = None;
    let mut headers = BTreeMap::new();
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        if word == "--header" || word == "-H" {
            let (header, value) = words.next()?.split_once(':')?;
            headers.insert(header.trim().to_owned(), value.trim().to_owned());
        } else if let Some(header) = word.strip_prefix("--header=") {
            let (header, value) = header.split_once(':')?;
            headers.insert(header.trim().to_owned(), value.trim().to_owned());
        } else if word == "--transport"
            || word == "--host"
            || word == "--static-oauth-client-info"
            || word == "--debug-file"
        {
            words.next();
        } else if word.starts_with("http://") || word.starts_with("https://") {
            url.get_or_insert(word.clone());
        }
    }
    Some((url?, headers))
}

/// The servers of a JSON config's `key` object, in the shape Claude and omp
/// share: `{type, url, headers}` for HTTP, `{command, args}` for stdio.
pub fn json_servers(config: &serde_json::Value, key: &str) -> Vec<ImportServer> {
    let Some(servers) = config.get(key).and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    let mut list: Vec<ImportServer> = servers
        .iter()
        .map(|(name, entry)| {
            let text = |field: &str| entry.get(field).and_then(serde_json::Value::as_str);
            let headers = || -> BTreeMap<String, String> {
                entry
                    .get("headers")
                    .and_then(serde_json::Value::as_object)
                    .into_iter()
                    .flatten()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            };
            if entry.get("headersHelper").is_some() {
                let mut server = stdio_server(name);
                server.hint = "its headers come from a helper program: add it with `vendetta mcp add` and a secret reference".into();
                return server;
            }
            match (text("url"), text("command")) {
                (Some(url), None) => http_server(name, url, headers()),
                (_, Some(command)) => {
                    let args: Vec<String> = entry
                        .get("args")
                        .and_then(serde_json::Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|arg| arg.as_str().map(str::to_owned))
                        .collect();
                    match mcp_remote(command, &args) {
                        Some((url, headers)) => http_server(name, &url, headers),
                        None => stdio_server(name),
                    }
                }
                _ => stdio_server(name),
            }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_goes_only_from_an_entry_the_owner_listed() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("claude/skills");
        fs::create_dir_all(folder.join("same")).unwrap();
        fs::write(folder.join("same/SKILL.md"), "x").unwrap();
        // The name alone, or another folder's entry, removes nothing.
        assert_eq!(
            remove_listed(&folder, "same", &[]).unwrap(),
            Removal::NotListed
        );
        let elsewhere = root.path().join("codex/skills/same");
        assert_eq!(
            remove_listed(&root.path().join("none"), "same", &[]).unwrap(),
            Removal::Missing
        );
        assert_eq!(
            remove_listed(&folder, "same", &[elsewhere]).unwrap(),
            Removal::NotListed
        );
        assert!(folder.join("same").exists());
        let listed = [folder.join("same")];
        assert_eq!(
            remove_listed(&folder, "same", &listed).unwrap(),
            Removal::Removed
        );
        assert!(!folder.join("same").exists());
    }

    #[test]
    fn a_linked_skill_lists_its_real_path_and_removing_it_leaves_the_target() {
        let root = tempfile::tempdir().unwrap();
        let shared = root.path().join("agents/skills/proton-pass");
        fs::create_dir_all(&shared).unwrap();
        fs::write(
            shared.join("SKILL.md"),
            "---\nname: proton-pass\ndescription: Passwords\n---\n",
        )
        .unwrap();
        let folder = root.path().join("claude/skills");
        fs::create_dir_all(folder.join("plain")).unwrap();
        fs::write(
            folder.join("plain/SKILL.md"),
            "---\nname: plain\ndescription: Own\n---\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&shared, folder.join("proton-pass")).unwrap();
        let listed = skills_in(&folder, |_, _| false);
        let linked = listed.iter().find(|s| s.name == "proton-pass").unwrap();
        assert_eq!(linked.path, folder.join("proton-pass"));
        assert_eq!(linked.real_path, fs::canonicalize(&shared).unwrap());
        let plain = listed.iter().find(|s| s.name == "plain").unwrap();
        assert_eq!(
            plain.real_path,
            fs::canonicalize(folder.join("plain")).unwrap()
        );
        // The link goes, the shared folder and its files stay; a plain folder goes whole.
        assert_eq!(
            remove_skill(&folder, "proton-pass").unwrap(),
            Removal::Removed
        );
        assert!(!folder.join("proton-pass").exists() && shared.join("SKILL.md").is_file());
        assert_eq!(remove_skill(&folder, "plain").unwrap(), Removal::Removed);
        assert!(!folder.join("plain").exists());
        assert_eq!(remove_skill(&folder, "plain").unwrap(), Removal::Missing);
    }

    #[test]
    fn a_skill_folder_that_is_a_checkout_of_its_own_stays() {
        let root = tempfile::tempdir().unwrap();
        let skill = root.path().join("my-skill");
        fs::create_dir_all(skill.join(".git")).unwrap();
        fs::write(skill.join("SKILL.md"), "x").unwrap();
        assert!(matches!(
            remove_skill(root.path(), "my-skill").unwrap(),
            Removal::Kept(_)
        ));
        assert!(skill.join("SKILL.md").is_file());
    }

    #[test]
    fn a_link_loop_ends_and_a_big_skill_text_is_read_in_part() {
        let root = tempfile::tempdir().unwrap();
        let skill = root.path().join("loop");
        fs::create_dir_all(skill.join("a")).unwrap();
        fs::write(skill.join("a/f"), "12345").unwrap();
        std::os::unix::fs::symlink(&skill, skill.join("a/back")).unwrap();
        fs::write(
            skill.join("SKILL.md"),
            format!("---\ndescription: d\n---\n{}", "x".repeat(1 << 20)),
        )
        .unwrap();
        let listed = skills_in(root.path(), |_, _| false);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].description, "d");
        assert!(listed[0].files >= 2 && listed[0].files < 100);
    }

    #[test]
    fn an_entry_inside_a_git_tree_stays_and_a_link_outside_one_pointing_in_goes() {
        let root = tempfile::tempdir().unwrap();
        let tree = root.path().join("dotfiles");
        let inside = tree.join("skills");
        fs::create_dir_all(inside.join("kept")).unwrap();
        fs::create_dir_all(tree.join(".git")).unwrap();
        fs::write(inside.join("kept/SKILL.md"), "---\nname: kept\n---\n").unwrap();
        // A skills folder that is a link into the tree: its entries are in the tree.
        let linked = root.path().join("harness-skills");
        std::os::unix::fs::symlink(&inside, &linked).unwrap();
        let canonical = fs::canonicalize(&tree).unwrap();
        assert_eq!(
            remove_skill(&inside, "kept").unwrap(),
            Removal::Kept(canonical.clone())
        );
        assert_eq!(
            remove_skill(&linked, "kept").unwrap(),
            Removal::Kept(canonical)
        );
        assert!(
            inside.join("kept/SKILL.md").is_file(),
            "the tree lost a file"
        );
        let mut done = crate::wire::ImportDone::default();
        remove_skill(&inside, "kept")
            .unwrap()
            .record("kept", &mut done);
        assert!(done.removed.skills.is_empty());
        assert!(
            done.skipped[0].why.starts_with("kept: in a git checkout ("),
            "{:?}",
            done.skipped
        );
        // A link inside the tree that points outside it: the entry sits in the tree, so it stays.
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, inside.join("away")).unwrap();
        assert!(matches!(
            remove_skill(&inside, "away").unwrap(),
            Removal::Kept(_)
        ));
        assert!(inside.join("away").is_symlink());
        // A real folder outside any tree holding a link into the tree: only the link goes.
        let outside = root.path().join("claude-skills");
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(inside.join("kept"), outside.join("kept")).unwrap();
        assert_eq!(remove_skill(&outside, "kept").unwrap(), Removal::Removed);
        assert!(!outside.join("kept").exists() && inside.join("kept/SKILL.md").is_file());
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn a_wrapped_url_is_the_url_and_a_token_in_its_header_blocks_it() {
        let (url, headers) = mcp_remote(
            "npx",
            &strings(&[
                "-y",
                "mcp-remote",
                "https://m.example/mcp",
                "--header",
                "Authorization: Bearer ${TOKEN}",
                "--transport",
                "http-only",
            ]),
        )
        .unwrap();
        assert_eq!(url, "https://m.example/mcp");
        let server = http_server("m", &url, headers);
        assert_eq!(server.state, ImportState::Blocked);
        assert!(server.headers.is_empty() && !server.hint.contains("TOKEN"));
        assert!(mcp_remote("node", &strings(&["server.js"])).is_none());
        assert!(mcp_remote("/usr/bin/mcp-remote", &strings(&["https://a.example/x"])).is_some());
    }

    #[test]
    fn headers_pass_only_as_references_or_plain_ones() {
        let h = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        let ok = http_server(
            "a",
            "https://a",
            h(&[("Authorization", "Bearer {pass://V/I}"), ("Accept", "x")]),
        );
        assert_eq!(ok.state, ImportState::Importable);
        assert_eq!(ok.headers.len(), 2);
        assert_eq!(
            http_server("a", "https://a", h(&[("X-Api-Key", "sk-live-abc")])).state,
            ImportState::Blocked
        );
        assert_eq!(
            http_server("a", "https://a", BTreeMap::new()).state,
            ImportState::Importable
        );
        // The library's own rule: an open brace, or a literal secret beside a
        // reference, is a literal.
        for literal in [
            "Bearer {pass://a/b",
            "Bearer sk-live-0123456789abcdef{a://b/c}",
            "x} {local://a/b}",
        ] {
            assert_eq!(
                http_server("a", "https://a", h(&[("Authorization", literal)])).state,
                ImportState::Blocked,
                "{literal}"
            );
        }
    }

    #[test]
    fn the_description_reads_plain_quoted_and_block_forms() {
        assert_eq!(
            description("---\nname: a\ndescription: \"Does a thing\"\n---\nbody"),
            "Does a thing"
        );
        assert_eq!(
            description("---\nname: a\ndescription: >\n  one\n  two\n---\nx"),
            "one two"
        );
        assert_eq!(description("no frontmatter"), "");
    }

    #[test]
    fn a_skill_of_the_owners_with_the_folders_name_is_a_clash_and_vendettas_link_is_not() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("tools/agents/shared");
        for name in ["pass", "mine", "fresh"] {
            fs::create_dir_all(folder.join("skills").join(name)).unwrap();
            fs::write(
                folder.join("skills").join(name).join("SKILL.md"),
                "---\n---\n",
            )
            .unwrap();
        }
        let own = root.path().join("claude/skills");
        fs::create_dir_all(own.join("pass")).unwrap();
        fs::create_dir_all(&own).unwrap();
        // Vendetta's own link to one of them is no clash; the owner's folder of the name is.
        std::os::unix::fs::symlink(folder.join("skills/mine"), own.join("mine")).unwrap();
        let clashes = skill_clashes(&folder, &own);
        assert_eq!(
            clashes.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["pass"]
        );
        // Vendetta's own Claude Mod of the shared skill's name is no clash; another folder is.
        fs::create_dir_all(folder.join("skills/vendetta")).unwrap();
        fs::write(folder.join("skills/vendetta/SKILL.md"), "---\n---\n").unwrap();
        fs::create_dir_all(own.join("vendetta/.claude-plugin")).unwrap();
        fs::write(
            own.join("vendetta/.claude-plugin/plugin.json"),
            r#"{"name": "vendetta"}"#,
        )
        .unwrap();
        let names = |found: Vec<Skipped>| found.into_iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(names(skill_clashes(&folder, &own)), ["pass"]);
        fs::write(
            own.join("vendetta/.claude-plugin/plugin.json"),
            r#"{"name": "mine"}"#,
        )
        .unwrap();
        assert_eq!(names(skill_clashes(&folder, &own)), ["pass", "vendetta"]);
    }

    #[test]
    fn a_hosts_and_a_containers_folder_are_vendettas_and_others_are_not() {
        for yes in [
            "/home/a/.local/state/vendetta/tools/agents/shared",
            "/run/vendetta-tools/shared",
        ] {
            assert!(registered_folder(yes), "{yes}");
        }
        for no in [
            "/home/a/mine/shared",
            "/run/other/shared",
            "/run/vendetta-tools",
        ] {
            assert!(!registered_folder(no), "{no}");
        }
    }
}
