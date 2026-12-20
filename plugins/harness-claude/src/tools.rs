//! The central tools in Claude: a target's folder is a plugin every session
//! loads in place, through `CLAUDE_CODE_PLUGIN_DIRS` in the user's
//! `settings.json` `env` (read by sessions the owner starts by hand, with
//! the folder's skills as `shared:NAME` and its `.mcp.json` as the gateway);
//! `import` reads the owner's own skills and `mcpServers` in `.claude.json`.
//! Edits keep every other entry and the file's formatting.

use anyhow::{Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};
use vendetta_harness::{
    config_edit, tools_import,
    wire::{
        ImportDone, ImportList, ImportRemoved, ImportRequest, Imported, RegisterRequest,
        Registered, Skipped,
    },
};

const VARIABLE: &str = "CLAUDE_CODE_PLUGIN_DIRS";
const HOW: &str = "settings env CLAUDE_CODE_PLUGIN_DIRS";

/// Where Claude keeps what `tools` reads and edits.
pub(crate) struct Paths {
    /// Claude's folder: `settings.json`, `skills/`.
    pub config: PathBuf,
    /// Claude's state file, with the owner's MCP servers.
    pub state: PathBuf,
}

impl Paths {
    /// `CLAUDE_CONFIG_DIR`, else `~/.claude` and `~/.claude.json`.
    pub fn current() -> Result<Self> {
        let home = || -> Result<PathBuf> {
            Ok(std::env::var_os("HOME").context("HOME is not set")?.into())
        };
        Ok(
            match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|value| !value.is_empty()) {
                Some(config) => Self {
                    state: PathBuf::from(&config).join(".claude.json"),
                    config: config.into(),
                },
                None => Self {
                    config: home()?.join(".claude"),
                    state: home()?.join(".claude.json"),
                },
            },
        )
    }
}

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

/// A folder Vendetta registered: a target's `…/tools/TARGET/shared`.
fn ours(entry: &str) -> bool {
    let path = Path::new(entry);
    path.file_name().is_some_and(|name| name == "shared")
        && path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .is_some_and(|name| name == "tools")
}

pub(crate) fn register(paths: &Paths, request: &RegisterRequest) -> Result<Registered> {
    let file = paths.config.join("settings.json");
    let text = read(&file)?;
    let current = config_edit::parse(text.as_deref().unwrap_or_default())
        .with_context(|| format!("{} is not JSON", file.display()))?;
    let dir = request.dir.to_str().context("the folder must be UTF-8")?;
    let held = current["env"][VARIABLE].as_str().unwrap_or_default();
    // The owner's own entries stay; Vendetta's whose folder is gone go with
    // this one; this one is added unless it is gone.
    let mut entries: Vec<&str> = held
        .split(':')
        .filter(|entry| !entry.is_empty() && *entry != dir)
        .filter(|entry| !ours(entry) || Path::new(entry).exists())
        .collect();
    if !request.gone {
        entries.push(dir);
    }
    let next = entries.join(":");
    let edited = if next.is_empty() {
        config_edit::remove(text.as_deref().unwrap_or_default(), &["env", VARIABLE])?
    } else {
        config_edit::set(
            text.as_deref().unwrap_or_default(),
            &["env", VARIABLE],
            &serde_json::Value::String(next),
        )?
    };
    if text.is_some() || !edited.trim().is_empty() && edited.trim() != "{}" {
        config_edit::write_if_changed(&file, text.as_deref(), &edited)?;
    }
    Ok(Registered {
        registered: !request.gone,
        removed: request.gone,
        how: HOW.into(),
        clashes: Vec::new(),
    })
}

pub(crate) fn import(paths: &Paths, request: &ImportRequest) -> Result<Imported> {
    let skills = paths.config.join("skills");
    let state = read(&paths.state)?;
    match request {
        ImportRequest::List => {
            let config = config_edit::parse(state.as_deref().unwrap_or_default())
                .with_context(|| format!("{} is not JSON", paths.state.display()))?;
            Ok(Imported::List(ImportList {
                harness: "claude".into(),
                // The Mod's own folder is Vendetta's.
                skills: tools_import::skills_in(&skills, |name, _| name == "vendetta"),
                servers: tools_import::json_servers(&config, "mcpServers")
                    .into_iter()
                    .filter(|server| server.name != "vendetta")
                    .collect(),
            }))
        }
        ImportRequest::Remove {
            skills: names,
            servers,
        } => {
            let mut done = ImportDone {
                removed: ImportRemoved::default(),
                skipped: Vec::new(),
            };
            let skip = |name: &String, why: &str| Skipped {
                name: name.clone(),
                why: why.into(),
            };
            for name in names {
                if name == "vendetta" {
                    done.skipped.push(skip(name, "Vendetta's own"));
                } else if tools_import::remove_skill(&skills, name)? {
                    done.removed.skills.push(name.clone());
                } else {
                    done.skipped.push(skip(name, "not found"));
                }
            }
            let mut text = state.clone();
            let held = config_edit::parse(state.as_deref().unwrap_or_default())?;
            for name in servers {
                if name == "vendetta" {
                    done.skipped.push(skip(name, "Vendetta's own"));
                } else if held["mcpServers"].get(name).is_none() {
                    done.skipped.push(skip(name, "not found"));
                } else {
                    text = Some(config_edit::remove(
                        text.as_deref().unwrap_or_default(),
                        &["mcpServers", name],
                    )?);
                    done.removed.servers.push(name.clone());
                }
            }
            if text != state {
                config_edit::write_if_changed(
                    &paths.state,
                    state.as_deref(),
                    text.as_deref().unwrap_or_default(),
                )?;
            }
            Ok(Imported::Done(done))
        }
    }
}
