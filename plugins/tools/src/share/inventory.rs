//! The admin's skills and MCP servers, read as the admin: names, descriptions,
//! and states leave this module for the worker; a server's definition
//! (command, args, env, URL, headers) stays in memory here, for the bridge.
use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use vendetta_library::scan;

/// A skill at most this large, in bytes and files, is shared.
pub const MAX_SKILL_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_SKILL_FILES: usize = 4000;
/// Descriptions are cut to this many characters.
const DESCRIPTION: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ok,
    Refused,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Refused => "refused",
        }
    }
}

/// One file of a skill: its path inside the skill, whether it runs, and its digest.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub relative: PathBuf,
    pub executable: bool,
    pub source: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub source: String,
    pub state: State,
    pub reason: Option<String>,
    /// The content's digest: the copy's name and what tells a change.
    pub hash: String,
    pub files: Vec<File>,
    /// Folders, empty ones included, inside the skill.
    pub folders: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Stdio,
    Http,
    Sse,
}

impl Transport {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
            Self::Sse => "sse",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Server {
    pub name: String,
    pub transport: Transport,
    pub source: String,
    pub state: State,
    pub reason: Option<String>,
    /// The definition, with `${VAR}` expanded: never leaves this plugin.
    pub definition: Value,
    /// For a plugin's server, its folder (`CLAUDE_PLUGIN_ROOT`).
    pub root: Option<PathBuf>,
    pub hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub skills: BTreeMap<String, Skill>,
    pub servers: BTreeMap<String, Server>,
}

impl Inventory {
    /// What the worker gets: names, descriptions, states, and reasons.
    pub fn report(&self) -> Value {
        json!({
            "skills": self.skills.values().map(|skill| json!({
                "id": skill.name, "name": skill.name, "description": skill.description,
                "source": skill.source, "state": skill.state.name(), "reason": skill.reason,
            })).collect::<Vec<_>>(),
            "mcp": self.servers.values().map(|server| json!({
                "id": server.name, "name": server.name, "transport": server.transport.name(),
                "source": server.source, "state": server.state.name(), "reason": server.reason,
            })).collect::<Vec<_>>(),
        })
    }
}

/// A skill or server name as it may appear in a folder or a JSON key.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.')
}

fn refused(name: &str, source: &str, description: String, reason: String) -> Skill {
    Skill {
        name: name.to_owned(),
        description,
        source: source.to_owned(),
        state: State::Refused,
        reason: Some(reason),
        hash: String::new(),
        files: Vec::new(),
        folders: Vec::new(),
    }
}

/// Reads one skill whole: its files, the scan, and its digest.
pub fn read_skill(name: &str, source: &str, root: &Path, reviewed: &[String]) -> Skill {
    let description = std::fs::read_to_string(root.join("SKILL.md"))
        .map(|text| description(&text))
        .unwrap_or_default();
    let mut files = Vec::new();
    let mut folders = Vec::new();
    let mut bytes = 0u64;
    let mut stack = vec![PathBuf::new()];
    let mut digest = Sha256::new();
    while let Some(relative) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&relative)) else {
            return refused(
                name,
                source,
                description,
                "A folder in it cannot be read".into(),
            );
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if entry.file_name() == ".git" {
                continue;
            }
            let path = relative.join(entry.file_name());
            let shown = format!("{name}/{}", path.display());
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                return refused(name, source, description, format!("{shown} cannot be read"));
            };
            // A link inside the skill is followed only to a place inside it.
            let (target, meta) = if meta.file_type().is_symlink() {
                match std::fs::canonicalize(entry.path()) {
                    Ok(target) if target.starts_with(root) => {
                        let Ok(meta) = std::fs::metadata(&target) else {
                            return refused(
                                name,
                                source,
                                description,
                                format!("{shown} cannot be read"),
                            );
                        };
                        (target, meta)
                    }
                    _ => {
                        return refused(
                            name,
                            source,
                            description,
                            format!("{shown} links outside the skill"),
                        );
                    }
                }
            } else {
                (entry.path(), meta)
            };
            if meta.is_dir() {
                folders.push(path.clone());
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                return refused(
                    name,
                    source,
                    description,
                    format!("{shown} is not a plain file"),
                );
            }
            if let Some(reason) = scan::named(&path) {
                return refused(name, source, description, format!("{shown} {reason}"));
            }
            bytes += meta.len();
            if bytes > MAX_SKILL_BYTES || files.len() >= MAX_SKILL_FILES {
                return refused(
                    name,
                    source,
                    description,
                    "It is larger than 32 MiB or 4,000 files".into(),
                );
            }
            let Ok(content) = std::fs::read(&target) else {
                return refused(name, source, description, format!("{shown} cannot be read"));
            };
            let file_hash = hex(&Sha256::digest(&content));
            if scan::secret_shaped(&content)
                && !reviewed
                    .iter()
                    .any(|entry| *entry == format!("{shown}:{file_hash}"))
            {
                return refused(
                    name,
                    source,
                    description,
                    format!("{shown} looks like it holds a secret"),
                );
            }
            let executable = meta.permissions().mode() & 0o111 != 0;
            digest.update(path.as_os_str().as_encoded_bytes());
            digest.update([0, u8::from(executable)]);
            digest.update(file_hash.as_bytes());
            files.push(File {
                relative: path,
                executable,
                source: target,
            });
        }
    }
    folders.sort();
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    Skill {
        name: name.to_owned(),
        description,
        source: source.to_owned(),
        state: State::Ok,
        reason: None,
        hash: hex(&digest.finalize())[..16].to_owned(),
        files,
        folders,
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The `description` of a SKILL.md's front matter, on one line.
pub fn description(text: &str) -> String {
    let Some(front) = text
        .strip_prefix("---")
        .and_then(|rest| rest.split_once("\n---"))
        .map(|(front, _)| front)
    else {
        return String::new();
    };
    let lines: Vec<&str> = front.lines().collect();
    let Some(index) = lines
        .iter()
        .position(|line| line.starts_with("description:"))
    else {
        return String::new();
    };
    let first = lines[index]["description:".len()..].trim();
    let mut text = if first.is_empty() || first.starts_with('|') || first.starts_with('>') {
        lines[index + 1..]
            .iter()
            .take_while(|line| line.starts_with(' ') || line.starts_with('\t') || line.is_empty())
            .map(|line| line.trim())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        first.to_owned()
    };
    for quote in ['"', '\''] {
        if text.len() >= 2 && text.starts_with(quote) && text.ends_with(quote) {
            text = text[1..text.len() - 1].to_owned();
        }
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.char_indices().nth(DESCRIPTION) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

pub fn server(name: &str, definition: &Value, source: &str, root: Option<&Path>) -> Option<Server> {
    if !valid_name(name) || !definition.is_object() {
        return None;
    }
    let mut definition = definition.clone();
    expand(&mut definition, root);
    let transport = match definition["type"].as_str() {
        None | Some("stdio") if definition["command"].is_string() => Transport::Stdio,
        Some("http") | Some("streamable-http") => Transport::Http,
        Some("sse") => Transport::Sse,
        None if definition["url"].is_string() => Transport::Http,
        _ => return None,
    };
    let (state, reason) = match transport {
        Transport::Sse => (
            State::Refused,
            Some("It uses the old SSE transport, which can't be shared".to_owned()),
        ),
        _ => (State::Ok, None),
    };
    let hash = hex(&Sha256::digest(definition.to_string().as_bytes()))[..16].to_owned();
    Some(Server {
        name: name.to_owned(),
        transport,
        source: source.to_owned(),
        state,
        reason,
        definition,
        root: root.map(Path::to_path_buf),
        hash,
    })
}

/// `${VAR}` and `${VAR:-default}` in every string, as Claude expands them;
/// `${CLAUDE_PLUGIN_ROOT}` is a plugin's folder. An unset `${VAR}` with no
/// default stays as written, as in Claude: the server may expand it itself
/// from its own environment (`pass-cli run`, `mcp-remote`'s headers).
fn expand(value: &mut Value, root: Option<&Path>) {
    match value {
        Value::String(text) => *text = expand_text(text, root),
        Value::Array(items) => items.iter_mut().for_each(|item| expand(item, root)),
        Value::Object(map) => map.values_mut().for_each(|item| expand(item, root)),
        _ => {}
    }
}

pub fn expand_text(text: &str, root: Option<&Path>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &rest[start + 2..start + end];
        let (variable, default) = match inner.split_once(":-") {
            Some((variable, default)) => (variable, Some(default)),
            None => (inner, None),
        };
        let value = if variable == "CLAUDE_PLUGIN_ROOT" {
            root.map(|root| root.display().to_string())
        } else {
            std::env::var(variable).ok()
        };
        match value.or(default.map(str::to_owned)) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + end + 1]),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// A stdio server's environment, its own over the plugin's.
pub fn environment(definition: &Value) -> Map<String, Value> {
    definition["env"].as_object().cloned().unwrap_or_default()
}

/// The modification time of a file, for cheap change checks.
pub fn mtime(path: &Path) -> Option<u128> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|time| time.as_nanos())
}

pub fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&std::fs::read(path)?).with_context(|| format!("{}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_fold_block_scalars() {
        assert_eq!(
            description("---\nname: x\ndescription: >\n  One\n  two\nother: y\n---\n"),
            "One two"
        );
        assert_eq!(description("no front matter"), "");
    }
}
