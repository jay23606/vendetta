//! `install` writes Vendetta's agy plugin, `~/.gemini/config/plugins/vendetta`:
//! its manifest and its `hooks.json`, each event running this program's
//! `hook`; `tools_register` adds links in it to a target's skills and MCP
//! entry. agy loads every plugin there; nothing else of agy's is changed.
//! Launches trust their workspace in agy's settings first, as its trust
//! dialog would.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// The events the plugin hooks.
pub const EVENTS: &[&str] = &[
    "SessionStart",
    "PreInvocation",
    "PreToolUse",
    "PostToolUse",
    "PostInvocation",
    "Stop",
];
/// Per-event seconds; the slowest event asks the worker twice, 3 s each.
const TIMEOUT: u64 = 10;

/// `~/.gemini`, under `VENDETTA_TEST_HARNESS_HOME` when a test names one.
pub fn tools_gemini_home() -> Result<PathBuf> {
    match vendetta_harness::tools_import::test_home() {
        Some(home) => Ok(home.join(".gemini")),
        None => crate::index::gemini_home(None).context("No home folder"),
    }
}

/// The plugin folder `tools_register` links into: under a test's own home when
/// `VENDETTA_TEST_HARNESS_HOME` names one.
pub fn tools_plugin_dir() -> Result<PathBuf> {
    Ok(tools_gemini_home()?.join("config/plugins/vendetta"))
}

pub fn plugin_dir() -> Result<PathBuf> {
    Ok(crate::index::gemini_home(None)
        .context("No home folder")?
        .join("config/plugins/vendetta"))
}

/// The plugin's `hooks.json`, every event running `executable hook`; what it
/// prints is agy's answer, and a missing or failing program answers nothing.
pub fn hooks(executable: &Path) -> Value {
    let command = format!(
        "{} hook 2>/dev/null || true",
        quote(&executable.to_string_lossy())
    );
    let handler = json!({"type": "command", "command": command, "timeout": TIMEOUT});
    let mut events = serde_json::Map::new();
    for event in EVENTS {
        let entry = if event.ends_with("ToolUse") {
            json!([{"matcher": "*", "hooks": [handler.clone()]}])
        } else {
            json!([handler.clone()])
        };
        events.insert((*event).into(), entry);
    }
    json!({ "vendetta": Value::Object(events) })
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

pub fn install(executable: &Path) -> Result<()> {
    let dir = plugin_dir()?;
    let manifest = json!({
        "name": "vendetta",
        "description": "Vendetta: this agent's status, the owner's note and workflows, and link checks.",
    });
    let files = [
        (dir.join("plugin.json"), format!("{manifest:#}\n")),
        (dir.join("hooks.json"), format!("{:#}\n", hooks(executable))),
    ];
    let mut changed = false;
    for (path, contents) in &files {
        changed |= vendetta_harness::install::install_extension_file(path, contents, Some(0o644))?;
    }
    if changed {
        println!(
            "Installed {}. New agy sessions load it; restart running ones to report their status.",
            dir.display()
        );
    } else {
        println!("Vendetta's Antigravity integration is already installed.");
    }
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let dir = plugin_dir()?;
    if !dir.exists() {
        println!("Vendetta's Antigravity integration is not installed.");
        return Ok(());
    }
    unlink_registered(&dir)?;
    for name in ["hooks.json", "plugin.json"] {
        let path = dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path).with_context(|| format!("Remove {}", path.display()))?;
        }
    }
    // Only its own files: a folder holding anything else stays.
    let _ = std::fs::remove_dir(&dir);
    println!("Removed {}.", dir.display());
    Ok(())
}

/// The plugin's links for a target's folder `dir`: its skills, and its MCP
/// entry, whose `mcpServers` agy reads as Claude does.
fn shared(dir: &Path) -> [(&'static str, PathBuf); 2] {
    [
        ("skills", dir.join("skills")),
        ("mcp_config.json", dir.join(".mcp.json")),
    ]
}

/// Whether the link at `path` points into a folder Vendetta registered.
fn registered_link(path: &Path) -> bool {
    std::fs::read_link(path).is_ok_and(|target| {
        target.parent().is_some_and(|folder| {
            vendetta_harness::tools_import::registered_folder(&folder.to_string_lossy())
        })
    })
}

/// Removes the plugin's links into registered folders; any other file or
/// link there is the owner's.
fn unlink_registered(plugin: &Path) -> Result<()> {
    for (name, _) in shared(Path::new("")) {
        let path = plugin.join(name);
        if registered_link(&path) {
            std::fs::remove_file(&path).with_context(|| format!("Remove {}", path.display()))?;
        }
    }
    Ok(())
}

/// Registers target folder `dir` in the plugin folder `plugin`: its skills and
/// MCP entry linked, replacing a link into another registered folder; with
/// `gone`, removes the links to it. Whether it changed anything.
pub fn register_in(plugin: &Path, dir: &Path, gone: bool) -> Result<bool> {
    let mut changed = false;
    for (name, target) in shared(dir) {
        let path = plugin.join(name);
        if gone {
            if std::fs::read_link(&path).is_ok_and(|current| current == target) {
                std::fs::remove_file(&path)?;
                changed = true;
            }
        } else {
            // A link into a folder that is gone, or into another registered one, is replaced.
            if registered_link(&path) {
                changed |= link(&path, &target)?;
            } else if path.symlink_metadata().is_err() {
                std::fs::create_dir_all(plugin)?;
                changed |= link(&path, &target)?;
            }
        }
    }
    Ok(changed)
}

/// Every folder agy loads user-global skills from (`~/.gemini/config/skills`
/// and `~/.gemini/skills`); `~/.agents/skills` is read by Vendetta's `agents`
/// import source alone.
pub fn skill_dirs(gemini: &Path) -> [PathBuf; 2] {
    [gemini.join("config/skills"), gemini.join("skills")]
}

/// The plugin's entries that are the owner's own (a file, a folder, or a link
/// to somewhere Vendetta did not register): left as they are, so not linked.
pub fn clashes(plugin: &Path) -> Vec<vendetta_harness::wire::Skipped> {
    shared(Path::new(""))
        .into_iter()
        .filter_map(|(name, _)| {
            let path = plugin.join(name);
            (path.symlink_metadata().is_ok() && !registered_link(&path)).then(|| {
                vendetta_harness::wire::Skipped {
                    name: name.to_owned(),
                    why: format!("{} is the owner's own", path.display()),
                }
            })
        })
        .collect()
}

/// Every clash for `tools_register`: the plugin's own entries plus any skill of
/// `dir` that already exists in agy's own skill folders.
pub fn all_clashes(
    plugin: &Path,
    dir: &Path,
    gemini: &Path,
) -> Vec<vendetta_harness::wire::Skipped> {
    let mut found = clashes(plugin);
    for own in skill_dirs(gemini) {
        found.extend(vendetta_harness::tools_import::skill_clashes(dir, &own));
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.dedup_by(|a, b| a.name == b.name);
    found
}

/// Lists or removes skills in agy's own skill folders; agy imports no MCP
/// servers.
pub fn import(
    gemini: &Path,
    request: &vendetta_harness::wire::ImportRequest,
) -> Result<vendetta_harness::wire::Imported> {
    use vendetta_harness::tools_import::{Removal, remove_listed, skills_in};
    use vendetta_harness::wire::{ImportDone, ImportList, ImportRequest, Imported, Skipped};
    let dirs = skill_dirs(gemini);
    match request {
        ImportRequest::List => {
            let mut skills = Vec::new();
            for dir in &dirs {
                skills.extend(skills_in(dir, |_, _| false));
            }
            skills.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
            Ok(Imported::List(ImportList {
                harness: "agy".into(),
                skills,
                ..Default::default()
            }))
        }
        ImportRequest::Remove {
            skills,
            servers,
            paths,
        } => {
            let mut done = ImportDone::default();
            for name in skills {
                let mut removed = false;
                let mut found_any = false;
                for dir in &dirs {
                    match remove_listed(dir, name, paths)? {
                        Removal::Missing => {}
                        Removal::Removed => {
                            found_any = true;
                            if !removed {
                                done.removed.skills.push(name.clone());
                                removed = true;
                            }
                        }
                        other => {
                            found_any = true;
                            other.record(name, &mut done);
                        }
                    }
                }
                if !found_any {
                    Removal::Missing.record(name, &mut done);
                }
            }
            for name in servers {
                done.skipped.push(Skipped {
                    name: name.clone(),
                    why: "not found".into(),
                });
            }
            Ok(Imported::Done(done))
        }
    }
}

/// Points `path` at `target`; a file or folder there that is not a link is
/// the owner's and stays. Whether it changed anything.
fn link(path: &Path, target: &Path) -> Result<bool> {
    match std::fs::read_link(path) {
        Ok(current) if current == target => return Ok(false),
        Ok(_) => std::fs::remove_file(path)?,
        Err(_) if path.symlink_metadata().is_ok() => return Ok(false),
        Err(_) => {}
    }
    std::os::unix::fs::symlink(target, path).with_context(|| format!("Link {}", path.display()))?;
    Ok(true)
}

/// Trusts the launch's folder and its git root in agy's settings
/// (`trustedWorkspaces`) and turns its feedback survey off
/// (`showFeedbackSurvey`) unless the owner set it, keeping every other
/// setting; with nothing to change, nothing is written.
pub fn trust(cwd: &Path) -> Result<()> {
    let settings = crate::index::data_dir(None)
        .context("No home folder")?
        .join("settings.json");
    let mut wanted = vec![cwd.to_path_buf()];
    if let Some(root) = git_root(cwd).filter(|root| root != cwd) {
        wanted.push(root);
    }
    trust_in(&settings, &wanted)
}

/// agy's setting for its feedback survey.
const SURVEY: &str = "showFeedbackSurvey";

pub fn trust_in(settings: &Path, folders: &[PathBuf]) -> Result<()> {
    let mut value: Value = match std::fs::read(settings) {
        Ok(raw) => serde_json::from_slice(&raw).with_context(|| {
            format!("{} is not JSON; agy will ask to trust", settings.display())
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(error.into()),
    };
    let object = value
        .as_object_mut()
        .context("agy's settings are not an object")?;
    if !object.contains_key("trustedWorkspaces") {
        object.insert("trustedWorkspaces".into(), json!([]));
    }
    let mut changed = false;
    // Drawn in place of the prompt box, it holds every send until answered.
    if !object.contains_key(SURVEY) {
        object.insert(SURVEY.into(), json!(false));
        changed = true;
    }
    let trusted = object
        .get_mut("trustedWorkspaces")
        .and_then(Value::as_array_mut)
        .context("trustedWorkspaces is not a list")?;
    for folder in folders {
        let folder = folder.to_string_lossy();
        if !trusted.iter().any(|known| known.as_str() == Some(&folder)) {
            trusted.push(json!(folder));
            changed = true;
        }
    }
    if !changed {
        return Ok(());
    }
    let dir = settings.parent().context("Settings have no folder")?;
    std::fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(".settings.json.vendetta-{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(format!("{value:#}\n").as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, settings)?;
    Ok(())
}

fn git_root(cwd: &Path) -> Option<PathBuf> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|root| PathBuf::from(root.trim_end_matches('\n')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_event_runs_the_hook_and_tool_events_match_every_tool() {
        let hooks = hooks(Path::new("/opt/it's/vendetta-harness-agy"));
        let events = hooks["vendetta"].as_object().unwrap();
        assert_eq!(events.len(), EVENTS.len());
        let command = events["Stop"][0]["command"].as_str().unwrap();
        assert_eq!(
            command,
            "'/opt/it'\\''s/vendetta-harness-agy' hook 2>/dev/null || true"
        );
        assert_eq!(events["PreToolUse"][0]["matcher"], "*");
        assert_eq!(events["PreToolUse"][0]["hooks"][0]["command"], command);
    }

    #[test]
    fn a_registered_folder_is_linked_and_the_owners_files_stay() {
        let root = tempfile::tempdir().unwrap();
        let plugin = root.path().join("plugin");
        let first = root.path().join("state/tools/host/shared");
        let second = root.path().join("other/tools/host/shared");
        std::fs::create_dir_all(&first).unwrap();
        assert!(register_in(&plugin, &first, false).unwrap());
        assert!(!register_in(&plugin, &first, false).unwrap());
        assert_eq!(
            std::fs::read_link(plugin.join("skills")).unwrap(),
            first.join("skills")
        );
        assert_eq!(
            std::fs::read_link(plugin.join("mcp_config.json")).unwrap(),
            first.join(".mcp.json")
        );
        // Another registered folder takes the links over.
        assert!(register_in(&plugin, &second, false).unwrap());
        assert_eq!(
            std::fs::read_link(plugin.join("skills")).unwrap(),
            second.join("skills")
        );
        // Removing the first, which holds no link now, changes nothing.
        assert!(!register_in(&plugin, &first, true).unwrap());
        assert!(register_in(&plugin, &second, true).unwrap());
        assert!(!plugin.join("skills").exists() && !plugin.join("mcp_config.json").is_symlink());
        // The owner's own file or folder is never replaced or removed.
        std::fs::create_dir(plugin.join("skills")).unwrap();
        std::fs::write(plugin.join("mcp_config.json"), "{}").unwrap();
        assert!(!register_in(&plugin, &first, false).unwrap());
        assert!(!register_in(&plugin, &first, true).unwrap());
        assert_eq!(clashes(&plugin).len(), 2);
        unlink_registered(&plugin).unwrap();
        assert!(plugin.join("skills").is_dir() && plugin.join("mcp_config.json").is_file());
        std::fs::remove_dir(plugin.join("skills")).unwrap();
        std::fs::remove_file(plugin.join("mcp_config.json")).unwrap();
        assert!(register_in(&plugin, &first, false).unwrap());
        assert!(clashes(&plugin).is_empty());
    }

    #[test]
    fn trusting_keeps_every_other_setting_and_writes_once() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        std::fs::write(&settings, r#"{"model": "x", "trustedWorkspaces": ["/a"]}"#).unwrap();
        trust_in(&settings, &[PathBuf::from("/a"), PathBuf::from("/b")]).unwrap();
        let value: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(value["model"], "x");
        assert_eq!(value["trustedWorkspaces"], json!(["/a", "/b"]));
        assert_eq!(value["showFeedbackSurvey"], false);
        let written = std::fs::metadata(&settings).unwrap().modified().unwrap();
        trust_in(&settings, &[PathBuf::from("/b")]).unwrap();
        assert_eq!(
            std::fs::metadata(&settings).unwrap().modified().unwrap(),
            written
        );
        let fresh = dir.path().join("new/settings.json");
        trust_in(&fresh, &[PathBuf::from("/c")]).unwrap();
        assert!(std::fs::read_to_string(&fresh).unwrap().contains("/c"));
        // The owner's own choice of the survey stays.
        std::fs::write(
            &settings,
            r#"{"showFeedbackSurvey": true, "trustedWorkspaces": []}"#,
        )
        .unwrap();
        trust_in(&settings, &[PathBuf::from("/a")]).unwrap();
        let value: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(value["showFeedbackSurvey"], true);
        std::fs::write(&settings, "not json").unwrap();
        assert!(trust_in(&settings, &[PathBuf::from("/d")]).is_err());
    }
}
