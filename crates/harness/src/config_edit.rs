//! Edits to a harness's JSON config that keep every other entry and the
//! file's formatting (indent, comments, order, line endings): what
//! `tools_register` and `tools_import` write. A path names nested objects
//! (`["env", "NAME"]`); a missing one is created.

use anyhow::{Context, Result, bail};
use jsonc_parser::{
    ParseOptions,
    cst::{CstInputValue, CstObject, CstRootNode},
};
use serde_json::Value;
use std::path::Path;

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

/// Writes `text` over `path` through a temporary file beside it that is then
/// renamed, when it differs from what is there: never a half-written config,
/// and no copy of the old one (a config may hold keys). The file keeps its
/// mode; a new one is private to its owner.
pub fn write_if_changed(path: &Path, old: Option<&str>, text: &str) -> Result<bool> {
    use std::{
        io::Write,
        os::unix::fs::{OpenOptionsExt, PermissionsExt},
    };
    if old == Some(text) {
        return Ok(false);
    }
    let directory = path.parent().context("The config has no parent folder")?;
    std::fs::create_dir_all(directory)?;
    let mode = std::fs::metadata(path)
        .map(|held| held.permissions().mode() & 0o7777)
        .unwrap_or(0o600);
    let name = path
        .file_name()
        .context("The config has no name")?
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
        file.write_all(text.as_bytes())?;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        std::fs::rename(&partial, path)?;
        Ok(())
    })();
    if written.is_err() && created {
        let _ = std::fs::remove_file(&partial);
    }
    written.with_context(|| format!("write {}", path.display()))?;
    Ok(true)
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
                        write_if_changed(&path, None, &format!("{{\"n\": {}}}\n", n * 100 + round))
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
        assert_eq!(left.len(), 2, "{left:?}");
    }

    #[test]
    fn a_write_is_atomic_keeps_the_mode_and_leaves_no_copy() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("mcp.json");
        // New: private to its owner.
        assert!(write_if_changed(&path, None, "{}\n").unwrap());
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        // Changed: the file keeps its mode, and nothing but it is left beside it.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(write_if_changed(&path, Some("{}\n"), "{\"a\": 1}\n").unwrap());
        assert!(!write_if_changed(&path, Some("{\"a\": 1}\n"), "{\"a\": 1}\n").unwrap());
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o640
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\"a\": 1}\n");
        let beside: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            beside,
            vec![std::ffi::OsString::from("mcp.json")],
            "{beside:?}"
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
