//! Edits to a harness's JSON config that keep every other entry and the
//! file's formatting (indent, comments, order, line endings): what
//! `tools_register` and `tools_import` write. A path names nested objects
//! (`["env", "NAME"]`); a missing one is created. The backups of every file
//! a harness writes follow [`Whose`].

use anyhow::{Context, Result, bail};
use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstObject, CstRootNode},
};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The value of `text`, comments allowed; `{}` for a file with nothing in it.
pub fn parse(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let root = CstRootNode::parse(text, &ParseOptions::default())
        .map_err(|error| anyhow::anyhow!("not JSON: {error}"))?;
    root.to_serde_value().context("holds no value")
}

fn input(value: &Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(flag) => CstInputValue::Bool(*flag),
        Value::Number(number) => CstInputValue::Number(number.to_string()),
        Value::String(text) => CstInputValue::String(text.clone()),
        Value::Array(items) => CstInputValue::Array(items.iter().map(input).collect()),
        Value::Object(fields) => CstInputValue::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), input(value)))
                .collect(),
        ),
    }
}

fn root(text: &str) -> Result<(CstRootNode, CstObject)> {
    let text = if text.trim().is_empty() { "{}" } else { text };
    let root = CstRootNode::parse(text, &ParseOptions::default())
        .map_err(|error| anyhow::anyhow!("not JSON: {error}"))?;
    let object = root
        .object_value()
        .context("its top level is not an object")?;
    Ok((root, object))
}

/// The object at `path` under `object`, created when `create`.
fn walk(mut object: CstObject, path: &[&str], create: bool) -> Result<Option<CstObject>> {
    for name in path {
        object = match object.get(name) {
            Some(prop) => match prop.object_value() {
                Some(next) => next,
                None if create => bail!("{name} is not an object"),
                None => return Ok(None),
            },
            None if create => object.object_value_or_set(name),
            None => return Ok(None),
        };
    }
    Ok(Some(object))
}

/// `text` with `value` at `path`, nothing else changed.
pub fn set(text: &str, path: &[&str], value: &Value) -> Result<String> {
    let (name, parents) = path.split_last().context("an empty path")?;
    let (root, object) = root(text)?;
    let parent = walk(object, parents, true)?.context("no parent")?;
    match parent.get(name) {
        Some(prop) => prop.set_value(input(value)),
        None => {
            parent.append(name, input(value));
        }
    }
    Ok(root.to_string())
}

/// `text` without the entry at `path`, nothing else changed; unchanged when
/// there is none. A parent left empty stays: it may be the owner's.
pub fn remove(text: &str, path: &[&str]) -> Result<String> {
    let (name, parents) = path.split_last().context("an empty path")?;
    let (root, object) = root(text)?;
    if let Some(parent) = walk(object, parents, false)?
        && let Some(prop) = parent.get(name)
    {
        prop.remove();
    }
    Ok(root.to_string())
}

/// Whose a file Vendetta writes is, which decides its backups: of the owner's
/// (settings.json, config.toml, config.yml, mcp.json, ...) one, replaced on
/// each change; of Vendetta's own (its Mods, extensions, links, lists) none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    Owner,
    Vendetta,
}

/// The one backup of the owner's file `path`: `NAME.vendetta.bak` beside it.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".vendetta.bak");
    path.with_file_name(name)
}

/// Removes the timestamped copies (`NAME.<millis>.bak`) earlier installs kept
/// beside Vendetta's own file `path`; the file itself and anything else stay.
pub fn remove_old_backups(path: &Path) -> Result<()> {
    let (Some(directory), Some(name)) = (path.parent(), path.file_name()) else {
        return Ok(());
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Ok(());
    };
    let prefix = format!("{}.", name.to_string_lossy());
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(stamp) = file
            .to_str()
            .and_then(|file| file.strip_prefix(&prefix))
            .and_then(|rest| rest.strip_suffix(".bak"))
        else {
            continue;
        };
        if stamp.is_empty() || !stamp.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("remove {}", entry.path().display()));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Writes `text` over `path` when it differs from `old`, what the caller
/// read. The owner's file keeps what it held as its one backup
/// ([`backup_path`], private to its owner), replacing the last; Vendetta's
/// own keeps none. Both go through a temporary file beside them that is then
/// renamed: never a half-written file. The file keeps its mode; a new one is
/// private to its owner.
pub fn write_if_changed(path: &Path, old: Option<&str>, text: &str, whose: Whose) -> Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    if old == Some(text) {
        return Ok(false);
    }
    let held = match std::fs::read(path) {
        Ok(held) => Some(held),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    if let Some(held) = &held
        && whose == Whose::Owner
    {
        replace(&backup_path(path), held, 0o600)?;
    }
    let mode = std::fs::metadata(path)
        .map(|held| held.permissions().mode() & 0o7777)
        .unwrap_or(0o600);
    replace(path, text.as_bytes(), mode)?;
    Ok(true)
}

/// `bytes` as `path` with `mode`, through a temporary file beside it.
fn replace(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    use std::{
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    let directory = path.parent().context("The file has no parent folder")?;
    std::fs::create_dir_all(directory)?;
    let name = path
        .file_name()
        .context("The file has no name")?
        .to_string_lossy();
    // Its own name per call (process, counter, clock): another writer's file, or one a
    // dead process left, is never ours to open or remove.
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = format!(
        "{}-{}-{:x}",
        std::process::id(),
        CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    );
    let partial = directory.join(format!(".{name}.{unique}.partial"));
    let mut created = false;
    let written = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&partial)?;
        created = true;
        file.write_all(bytes)?;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        std::fs::rename(&partial, path)?;
        Ok(())
    })();
    if written.is_err() && created {
        let _ = std::fs::remove_file(&partial);
    }
    written.with_context(|| format!("write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OWNERS: &str = "{\n    // the owner's note\n    \"model\": \"opus\",\n    \"env\": {\n        \"A\": \"1\"\n    },\n    \"hooks\": {}\n}\n";

    #[test]
    fn writers_in_threads_and_a_stale_partial_do_not_collide() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("mcp.json");
        // What a dead process with this pid left.
        let stale = folder
            .path()
            .join(format!(".mcp.json.{}.partial", std::process::id()));
        std::fs::write(&stale, "stale").unwrap();
        std::thread::scope(|scope| {
            for n in 0..8 {
                let path = path.clone();
                scope.spawn(move || {
                    for round in 0..20 {
                        write_if_changed(
                            &path,
                            None,
                            &format!("{{\"n\": {}}}\n", n * 100 + round),
                            Whose::Owner,
                        )
                        .unwrap();
                    }
                });
            }
        });
        assert!(path.is_file());
        assert_eq!(std::fs::read_to_string(&stale).unwrap(), "stale");
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .collect();
        // The file, its one backup, and the stale partial.
        assert_eq!(left.len(), 3, "{left:?}");
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn the_owners_file_keeps_one_private_backup_replaced_on_each_change() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("mcp.json");
        // New: private to its owner, nothing to back up.
        assert!(write_if_changed(&path, None, "{}\n", Whose::Owner).unwrap());
        assert_eq!(mode(&path), 0o600);
        assert_eq!(names(folder.path()), ["mcp.json"]);
        // The owner's own earlier backups stay.
        let theirs = folder.path().join("mcp.json.vendetta-1795392568961.bak");
        std::fs::write(&theirs, "theirs").unwrap();
        // Changed: the file keeps its mode, and its last contents are the one backup.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(write_if_changed(&path, Some("{}\n"), "{\"a\": 1}\n", Whose::Owner).unwrap());
        assert!(
            !write_if_changed(&path, Some("{\"a\": 1}\n"), "{\"a\": 1}\n", Whose::Owner).unwrap()
        );
        assert_eq!(mode(&path), 0o640);
        let backup = backup_path(&path);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "{}\n");
        assert_eq!(mode(&backup), 0o600);
        for round in 2..6 {
            let old = std::fs::read_to_string(&path).unwrap();
            let text = format!("{{\"a\": {round}}}\n");
            assert!(write_if_changed(&path, Some(&old), &text, Whose::Owner).unwrap());
            assert_eq!(std::fs::read_to_string(&backup).unwrap(), old);
        }
        assert_eq!(
            names(folder.path()),
            [
                "mcp.json",
                "mcp.json.vendetta-1795392568961.bak",
                "mcp.json.vendetta.bak"
            ]
        );
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
    }

    #[test]
    fn vendettas_own_file_keeps_no_backup_and_its_old_pile_goes() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("tools.json");
        for round in 0..4 {
            let old = std::fs::read_to_string(&path).ok();
            let text = format!("{{\"n\": {round}}}\n");
            assert!(write_if_changed(&path, old.as_deref(), &text, Whose::Vendetta).unwrap());
        }
        assert_eq!(names(folder.path()), ["tools.json"]);
        for name in [
            "tools.json.1795392568961.bak",
            "tools.json.1796812452120.bak",
            "tools.json.vendetta.bak",
            "tools.json.old.bak",
            "other.json.1795392568961.bak",
        ] {
            std::fs::write(folder.path().join(name), "").unwrap();
        }
        remove_old_backups(&path).unwrap();
        assert_eq!(
            names(folder.path()),
            [
                "other.json.1795392568961.bak",
                "tools.json",
                "tools.json.old.bak",
                "tools.json.vendetta.bak"
            ]
        );
    }

    #[test]
    fn a_set_adds_one_entry_and_keeps_the_rest_byte_for_byte() {
        let text = set(OWNERS, &["env", "CLAUDE_CODE_PLUGIN_DIRS"], &json!("/d")).unwrap();
        assert!(text.contains("// the owner's note"));
        assert!(text.contains("\"A\": \"1\""));
        assert!(text.contains("\"CLAUDE_CODE_PLUGIN_DIRS\": \"/d\""));
        assert!(text.starts_with("{\n    // the owner's note\n    \"model\": \"opus\""));
        assert_eq!(
            parse(&text).unwrap()["env"],
            json!({"A": "1", "CLAUDE_CODE_PLUGIN_DIRS": "/d"})
        );
        // Setting the same again changes nothing.
        assert_eq!(
            set(&text, &["env", "CLAUDE_CODE_PLUGIN_DIRS"], &json!("/d")).unwrap(),
            text
        );
    }

    #[test]
    fn a_remove_takes_out_exactly_that_entry() {
        let added = set(OWNERS, &["env", "X"], &json!("/d")).unwrap();
        let removed = remove(&added, &["env", "X"]).unwrap();
        assert_eq!(parse(&removed).unwrap(), parse(OWNERS).unwrap());
        assert!(removed.contains("// the owner's note"));
        assert_eq!(remove(OWNERS, &["env", "none"]).unwrap(), OWNERS);
        assert_eq!(remove(OWNERS, &["nowhere", "x"]).unwrap(), OWNERS);
    }

    #[test]
    fn a_file_with_nothing_in_it_gets_the_entry_and_a_broken_one_is_refused() {
        let text = set("", &["mcp", "vendetta"], &json!({"type": "local"})).unwrap();
        assert_eq!(
            parse(&text).unwrap(),
            json!({"mcp": {"vendetta": {"type": "local"}}})
        );
        assert!(set("{ nope", &["a"], &json!(1)).is_err());
        assert!(set("[1]", &["a"], &json!(1)).is_err());
    }
}
