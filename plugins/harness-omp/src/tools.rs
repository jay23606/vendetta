//! The central tools in omp: a target's skills folder is a `skills.customDirectories`
//! entry in `~/.omp/agent/config.yml` and its gateway entry a `vendetta` server in
//! `~/.omp/agent/mcp.json`; both are user config, so sessions the owner starts by
//! hand get them. (omp's extension can add a skills folder at load but no MCP server.)
//! `import` reads the owner's own skills and `mcp.json`. Every edit keeps the other
//! entries and the file's comments, order and formatting.

use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};
use vendetta_harness::{
    config_edit, tools_import,
    wire::{
        ImportDone, ImportList, ImportRemoved, ImportRequest, Imported, RegisterRequest,
        Registered, Skipped,
    },
};
use yaml_edit::{Document, Mapping, Sequence};

const HOW: &str = "skills.customDirectories in config.yml and mcp.json's vendetta entry";

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

/// `config`'s `skills.customDirectories` without Vendetta's entries whose
/// folder is not `keep` and is gone, with `keep`'s skills folder added unless
/// `gone`. `None` when nothing changes.
pub(crate) fn directories(text: &str, keep: &Path, gone: bool) -> Result<Option<String>> {
    let wanted = keep.join("skills");
    let wanted = wanted.to_str().context("the folder must be UTF-8")?;
    if text.trim().is_empty() {
        return Ok((!gone).then(|| {
            format!(
                "skills:\n  customDirectories:\n    - {}\n",
                serde_json::json!(wanted)
            )
        }));
    }
    let document = Document::from_str(text)
        .map_err(|error| anyhow::anyhow!("config.yml is not YAML: {error}"))?;
    let root = document
        .as_mapping()
        .context("config.yml's top level is not a mapping")?;
    let skills = match root.get_mapping("skills") {
        Some(skills) => skills,
        None if gone => return Ok(None),
        None => {
            root.set("skills", Mapping::new());
            root.get_mapping("skills").context("skills was not added")?
        }
    };
    let list = match skills.get_sequence("customDirectories") {
        Some(list) => list,
        None if gone => return Ok(None),
        None => {
            skills.set("customDirectories", Sequence::new());
            skills
                .get_sequence("customDirectories")
                .context("customDirectories was not added")?
        }
    };
    let mut present = false;
    // From the end, so a removal leaves the indexes still to look at.
    let held: Vec<Option<String>> = list
        .values()
        .map(|value| value.as_scalar().map(|scalar| scalar.as_string()))
        .collect();
    for (index, entry) in held.iter().enumerate().rev() {
        let Some(entry) = entry else { continue };
        // Vendetta's entry is its folder's `skills`; the folder, not that
        // subfolder, tells whether the target is gone.
        let folder = Path::new(entry)
            .parent()
            .filter(|folder| tools_import::registered_folder(&folder.to_string_lossy()));
        if entry == wanted {
            if gone {
                list.remove(index);
            } else {
                present = true;
            }
        } else if folder.is_some_and(|folder| !folder.exists()) {
            list.remove(index);
        }
    }
    if !gone && !present {
        list.push(wanted);
    }
    // What this call added and emptied goes again; a `skills` of the owner's other keys stays.
    if gone && list.is_empty() {
        skills.remove("customDirectories");
        if skills.keys().count() == 0 {
            root.remove("skills");
        }
    }
    let out = document.to_string();
    Ok((out != text).then_some(out))
}

/// What the folder's `.mcp.json` says of the gateway.
enum Gateway {
    /// The folder or its `.mcp.json` is not there yet.
    NotThere,
    /// It names no gateway: no servers are shared.
    Absent,
    /// The entry, as omp's `mcp.json` takes it.
    Entry(Value),
}

fn gateway(dir: &Path) -> Result<Gateway> {
    let text = match fs::read_to_string(dir.join(".mcp.json")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Gateway::NotThere),
        Err(error) => {
            return Err(error).with_context(|| format!("{}/.mcp.json", dir.display()));
        }
    };
    let entry = config_edit::parse(&text)?["mcpServers"]["vendetta"].clone();
    Ok(if entry.is_object() {
        Gateway::Entry(entry)
    } else {
        Gateway::Absent
    })
}

/// Whether an `mcp.json` entry named `vendetta` is the gateway's.
fn gateway_entry(entry: &Value) -> bool {
    entry["args"]
        .as_array()
        .is_some_and(|args| args.iter().any(|arg| arg == "mcp-bridge"))
}

pub(crate) fn register(agent: &Path, request: &RegisterRequest) -> Result<Registered> {
    let config = agent.join("config.yml");
    let text = read(&config)?;
    if let Some(next) = directories(
        text.as_deref().unwrap_or_default(),
        &request.dir,
        request.gone,
    )? {
        config_edit::write_if_changed(
            &config,
            text.as_deref(),
            &next,
            vendetta_harness::config_edit::Whose::Owner,
        )?;
    }
    let file = agent.join("mcp.json");
    let held = read(&file)?;
    let current = config_edit::parse(held.as_deref().unwrap_or_default())
        .with_context(|| format!("{} is not JSON", file.display()))?;
    let own = &current["mcpServers"]["vendetta"];
    let mut clashes = if request.gone {
        Vec::new()
    } else {
        tools_import::skill_clashes(&request.dir, &agent.join("skills"))
    };
    if !request.gone && !own.is_null() && !gateway_entry(own) {
        clashes.push(Skipped {
            name: "vendetta".into(),
            why: format!("a server of that name is already in {}", file.display()),
        });
    }
    let take_out = || {
        (!own.is_null() && gateway_entry(own))
            .then(|| {
                config_edit::remove(
                    held.as_deref().unwrap_or_default(),
                    &["mcpServers", "vendetta"],
                )
            })
            .transpose()
    };
    let edited = if request.gone {
        take_out()?
    } else if own.is_null() || gateway_entry(own) {
        match gateway(&request.dir)? {
            Gateway::NotThere => None,
            // No servers shared: the gateway entry goes, the skills stay registered.
            Gateway::Absent => take_out()?,
            Gateway::Entry(entry) => (own != &entry)
                .then(|| {
                    config_edit::set(
                        held.as_deref().unwrap_or_default(),
                        &["mcpServers", "vendetta"],
                        &entry,
                    )
                })
                .transpose()?,
        }
    } else {
        // The owner's own server of that name stays.
        None
    };
    if let Some(edited) = edited {
        config_edit::write_if_changed(
            &file,
            held.as_deref(),
            &edited,
            vendetta_harness::config_edit::Whose::Owner,
        )?;
    }
    Ok(Registered {
        registered: !request.gone,
        removed: request.gone,
        how: HOW.into(),
        clashes,
        paths: vec![config, file],
    })
}

pub(crate) fn import(agent: &Path, request: &ImportRequest) -> Result<Imported> {
    let skills = agent.join("skills");
    let file = agent.join("mcp.json");
    let text = read(&file)?;
    let held = config_edit::parse(text.as_deref().unwrap_or_default())
        .with_context(|| format!("{} is not JSON", file.display()))?;
    match request {
        ImportRequest::List => Ok(Imported::List(ImportList {
            harness: "omp".into(),
            skills: tools_import::skills_in(&skills, |_, _| false),
            servers: tools_import::json_servers(&held, "mcpServers")
                .into_iter()
                .filter(|server| {
                    !(server.name == "vendetta" && gateway_entry(&held["mcpServers"]["vendetta"]))
                })
                .collect(),
        })),
        ImportRequest::Remove {
            skills: names,
            servers,
            paths: listed,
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
                tools_import::remove_listed(&skills, name, listed)?.record(name, &mut done);
            }
            let mut edited = text.clone();
            for name in servers {
                if held["mcpServers"].get(name).is_none() {
                    done.skipped.push(skip(name, "not found"));
                } else if name == "vendetta" && gateway_entry(&held["mcpServers"]["vendetta"]) {
                    done.skipped.push(skip(name, "Vendetta's own"));
                } else {
                    edited = Some(config_edit::remove(
                        edited.as_deref().unwrap_or_default(),
                        &["mcpServers", name],
                    )?);
                    done.removed.servers.push(name.clone());
                }
            }
            if edited != text {
                config_edit::write_if_changed(
                    &file,
                    text.as_deref(),
                    edited.as_deref().unwrap_or_default(),
                    vendetta_harness::config_edit::Whose::Owner,
                )?;
            }
            Ok(Imported::Done(done))
        }
    }
}

/// The folder omp keeps its config in: `PI_CODING_AGENT_DIR`, else `~/.omp/agent`.
pub(crate) fn agent_folder() -> Result<PathBuf> {
    if let Some(home) = vendetta_harness::tools_import::test_home() {
        return Ok(home.join(".omp/agent"));
    }
    crate::agent_dir(
        std::env::var_os("PI_CODING_AGENT_DIR"),
        std::env::var_os("HOME"),
    )
}
