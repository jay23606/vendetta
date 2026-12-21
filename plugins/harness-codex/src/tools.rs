//! The central tools in Codex: each skill of a target's folder is a link
//! `~/.codex/skills/NAME -> TARGET/shared/skills/NAME` (the link is the marker, a
//! name of the owner's is never replaced, and Codex reads a changed or new skill
//! at its next session), and the gateway is `[mcp_servers.vendetta]` in
//! `config.toml`, edited with `toml_edit`. `import` reads the owner's own skills
//! and `[mcp_servers]`. Edits keep every other entry and the file's formatting.

use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use toml_edit::{Array, DocumentMut, Item, Table, value};
use vendetta_harness::{
    tools_import,
    wire::{
        ImportDone, ImportList, ImportRemoved, ImportRequest, ImportServer, Imported,
        RegisterRequest, Registered, Skipped,
    },
};

const HOW: &str = "links in ~/.codex/skills and [mcp_servers.vendetta]";

/// Codex's home: `CODEX_HOME`, else `~/.codex`.
pub(crate) fn home() -> Result<PathBuf> {
    if let Some(home) = vendetta_harness::tools_import::test_home() {
        return Ok(home.join(".codex"));
    }
    Ok(
        match std::env::var_os("CODEX_HOME").filter(|home| !home.is_empty()) {
            Some(home) => PathBuf::from(home),
            None => {
                PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?).join(".codex")
            }
        },
    )
}

fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

/// The target a Vendetta link at `path` points to: a skill of a folder under
/// Vendetta's state directory (`tools/`), or a container's `/run/vendetta-tools`.
/// `None` for anything else, which is the owner's.
fn ours(path: &Path) -> Option<PathBuf> {
    let target = fs::read_link(path).ok()?;
    (target.starts_with(vendetta_protocol_rt::state_directory().join("tools"))
        || target.starts_with("/run/vendetta-tools"))
    .then_some(target)
}

/// The links of `skills` for target folder `dir`, as they should be.
fn link_skills(skills: &Path, dir: &Path, gone: bool) -> Result<Vec<Skipped>> {
    let source = dir.join("skills");
    let mut wanted: Vec<String> = Vec::new();
    if !gone {
        for entry in fs::read_dir(&source).into_iter().flatten().flatten() {
            if let Ok(name) = entry.file_name().into_string()
                && !name.starts_with('.')
                && entry.path().join("SKILL.md").is_file()
            {
                wanted.push(name);
            }
        }
        wanted.sort();
    }
    let mut clashes = Vec::new();
    if !wanted.is_empty() {
        fs::create_dir_all(skills)?;
    }
    for name in &wanted {
        let path = skills.join(name);
        let target = source.join(name);
        match path.symlink_metadata() {
            Err(_) => std::os::unix::fs::symlink(&target, &path)
                .with_context(|| format!("link {}", path.display()))?,
            Ok(_) => match ours(&path) {
                Some(current) if current == target => {}
                Some(_) => {
                    fs::remove_file(&path)?;
                    std::os::unix::fs::symlink(&target, &path)?;
                }
                None => clashes.push(Skipped {
                    name: name.clone(),
                    why: format!("a skill of that name is already in {}", skills.display()),
                }),
            },
        }
    }
    // Links of ours that this folder no longer has, or whose folder is gone.
    for entry in fs::read_dir(skills).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(target) = ours(&path) else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let here = target.starts_with(&source);
        if (here && !wanted.contains(&name)) || !target.exists() {
            fs::remove_file(&path)?;
        }
    }
    Ok(clashes)
}

/// Whether `[mcp_servers.vendetta]` is the gateway's.
fn gateway_entry(item: &Item) -> bool {
    item.get("args")
        .and_then(Item::as_array)
        .is_some_and(|args| args.iter().any(|arg| arg.as_str() == Some("mcp-bridge")))
}

/// `config.toml` with `[mcp_servers.vendetta]` set from the folder's `.mcp.json`
/// (or removed when `gone`); `None` when nothing changes. The owner's own server
/// of that name stays.
fn gateway(text: &str, dir: &Path, gone: bool) -> Result<Option<String>> {
    let mut document: DocumentMut = text.parse().context("config.toml is not TOML")?;
    // The folder, or its `.mcp.json`, may not be there yet; one that names no gateway (no
    // servers are shared) takes the entry out, as a removal does.
    let mut gone = gone;
    let mut entry = serde_json::Value::Null;
    if !gone {
        let text = match fs::read_to_string(dir.join(".mcp.json")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        // A file with nothing in it names no server.
        let json: serde_json::Value = if text.trim().is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(&text)?
        };
        entry = json["mcpServers"]["vendetta"].clone();
        gone = !entry.is_object();
    }
    let held = document
        .get("mcp_servers")
        .and_then(|servers| servers.get("vendetta"));
    if held.is_some_and(|held| !gateway_entry(held)) {
        return Ok(None);
    }
    if gone {
        if held.is_none() {
            return Ok(None);
        }
        let servers = document["mcp_servers"]
            .as_table_mut()
            .context("mcp_servers")?;
        servers.remove("vendetta");
        if servers.is_empty() {
            document.remove("mcp_servers");
        }
    } else {
        let command = entry["command"]
            .as_str()
            .context("the gateway entry names no command")?;
        let mut table = Table::new();
        table["command"] = value(command);
        let mut args = Array::new();
        for arg in entry["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a.as_str())
        {
            args.push(arg);
        }
        table["args"] = value(args);
        if !document.contains_key("mcp_servers") {
            let mut servers = Table::new();
            servers.set_implicit(true);
            document["mcp_servers"] = Item::Table(servers);
        }
        let servers = document["mcp_servers"]
            .as_table_mut()
            .context("mcp_servers is not a table")?;
        if servers.get("vendetta").is_some_and(|held| {
            held.to_string().trim() == table.to_string().trim() || same(held, &table)
        }) {
            return Ok(None);
        }
        servers["vendetta"] = Item::Table(table);
    }
    let out = document.to_string();
    Ok((out != text).then_some(out))
}

fn same(held: &Item, table: &Table) -> bool {
    held.get("command").and_then(Item::as_str) == table["command"].as_str()
        && held.get("args").map(|a| a.to_string().replace(' ', ""))
            == Some(table["args"].to_string().replace(' ', ""))
}

/// Whether the owner's own `[mcp_servers.vendetta]` stands in the way of the
/// gateway entry `dir`'s `.mcp.json` names.
fn owner_server_clashes(text: &str, dir: &Path) -> bool {
    let named = fs::read_to_string(dir.join(".mcp.json"))
        .ok()
        .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        .is_some_and(|json| json["mcpServers"]["vendetta"].is_object());
    named
        && text.parse::<DocumentMut>().is_ok_and(|document| {
            document
                .get("mcp_servers")
                .and_then(|servers| servers.get("vendetta"))
                .is_some_and(|held| !gateway_entry(held))
        })
}

pub(crate) fn register(home: &Path, request: &RegisterRequest) -> Result<Registered> {
    let mut clashes = link_skills(&home.join("skills"), &request.dir, request.gone)?;
    let config = home.join("config.toml");
    let text = read(&config)?;
    if !request.gone && owner_server_clashes(text.as_deref().unwrap_or_default(), &request.dir) {
        clashes.push(Skipped {
            name: "vendetta".into(),
            why: format!(
                "an MCP server of that name is already in {}",
                config.display()
            ),
        });
    }
    // Without a config there is nothing of the owner's to keep, and nothing to take out.
    if let Some(next) = gateway(
        text.as_deref().unwrap_or_default(),
        &request.dir,
        request.gone,
    )? {
        vendetta_harness::config_edit::write_if_changed(
            &config,
            text.as_deref(),
            &next,
            vendetta_harness::config_edit::Whose::Owner,
        )?;
    }
    Ok(Registered {
        registered: !request.gone,
        removed: request.gone,
        how: HOW.into(),
        clashes,
        paths: vec![home.join("skills"), config],
    })
}

fn servers(document: &DocumentMut) -> Vec<ImportServer> {
    let Some(table) = document.get("mcp_servers").and_then(Item::as_table_like) else {
        return Vec::new();
    };
    let mut list: Vec<ImportServer> = table
        .iter()
        .filter(|(name, item)| !(*name == "vendetta" && gateway_entry(item)))
        .map(|(name, item)| {
            let text = |key: &str| item.get(key).and_then(Item::as_str);
            if let Some(url) = text("url") {
                let mut headers: BTreeMap<String, String> = item
                    .get("http_headers")
                    .and_then(Item::as_table_like)
                    .into_iter()
                    .flat_map(|headers| headers.iter())
                    .filter_map(|(k, v)| Some((k.to_owned(), v.as_str()?.to_owned())))
                    .collect();
                // A variable's value is read from the environment: a secret by name.
                if let Some(variable) = text("bearer_token_env_var") {
                    headers.insert("Authorization".into(), format!("Bearer ${{{variable}}}"));
                }
                for (header, variable) in item
                    .get("env_http_headers")
                    .and_then(Item::as_table_like)
                    .into_iter()
                    .flat_map(|headers| headers.iter())
                    .filter_map(|(k, v)| Some((k.to_owned(), v.as_str()?.to_owned())))
                {
                    headers.insert(header, format!("${{{variable}}}"));
                }
                return tools_import::http_server(name, url, headers);
            }
            let args: Vec<String> = item
                .get("args")
                .and_then(Item::as_array)
                .into_iter()
                .flatten()
                .filter_map(|arg| arg.as_str().map(str::to_owned))
                .collect();
            match text("command").and_then(|command| tools_import::mcp_remote(command, &args)) {
                Some((url, headers)) => tools_import::http_server(name, &url, headers),
                None => tools_import::stdio_server(name),
            }
        })
        .collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

pub(crate) fn import(home: &Path, request: &ImportRequest) -> Result<Imported> {
    let skills = home.join("skills");
    let config = home.join("config.toml");
    let text = read(&config)?;
    let document: DocumentMut = text
        .as_deref()
        .unwrap_or_default()
        .parse()
        .with_context(|| format!("{} is not TOML", config.display()))?;
    match request {
        ImportRequest::List => Ok(Imported::List(ImportList {
            harness: "codex".into(),
            // `.system` is Codex's own; a link into a registered folder is Vendetta's.
            skills: tools_import::skills_in(&skills, |name, path| {
                name == ".system" || ours(path).is_some()
            }),
            servers: servers(&document),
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
                if ours(&skills.join(name)).is_some() {
                    done.skipped.push(skip(name, "Vendetta's own"));
                } else {
                    tools_import::remove_listed(&skills, name, listed)?.record(name, &mut done);
                }
            }
            let mut edited = document.clone();
            for name in servers {
                let held = edited.get("mcp_servers").and_then(|s| s.get(name));
                if held.is_none() {
                    done.skipped.push(skip(name, "not found"));
                } else if name == "vendetta" && held.is_some_and(gateway_entry) {
                    done.skipped.push(skip(name, "Vendetta's own"));
                } else if let Some(table) = edited["mcp_servers"].as_table_like_mut() {
                    table.remove(name);
                    done.removed.servers.push(name.clone());
                }
            }
            if !done.removed.servers.is_empty() {
                vendetta_harness::config_edit::write_if_changed(
                    &config,
                    None,
                    &edited.to_string(),
                    vendetta_harness::config_edit::Whose::Owner,
                )?;
            }
            Ok(Imported::Done(done))
        }
    }
}
