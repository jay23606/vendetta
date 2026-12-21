//! The central tools on the harnesses (docs/protocol.md, "Harness tools"):
//! each target's folder registered in every running harness after the tools
//! plugin reports it (`tools_register`), what each harness holds of the
//! owner's skills and servers listed and removed for `import`
//! (`tools_import`). The tools plugin never touches a harness; a harness
//! plugin never learns where the tools plugin keeps things.

use super::{harness_link, harness_plugins};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Mutex,
};
use vendetta_harness::wire::{
    ImportRequest, Imported, RegisterRequest, Registered, ReloadRequest, Skipped,
};

/// The folder of each target now, and the revision it reflects.
static DESIRED: Mutex<BTreeMap<String, (PathBuf, Content)>> = Mutex::new(BTreeMap::new());

/// What a target's folder holds, as its report says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content {
    pub revision: Option<u64>,
    /// `sha256:<hex>` over the skills' names and hashes.
    pub skills: String,
    /// Whether `.mcp.json` names the gateway.
    pub gateway: bool,
}
/// The sessions told to restart, once each, never once per revision.
static TOLD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// The most sessions remembered as told.
const MOST_TOLD: usize = 4096;
/// What each harness did with each target, as `vendetta tools status` shows.
static DONE: Mutex<BTreeMap<(String, String), Outcome>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    pub harness: String,
    pub target: String,
    pub dir: PathBuf,
    /// `registered`, `unsupported`, or `error`.
    pub state: &'static str,
    /// How the harness loads the folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub how: String,
    /// The harness files the registration touches.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The error, when `state` is `error`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// Skills the harness left alone because the name is the owner's own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clashes: Vec<Skipped>,
}

/// Whether harness `id` has a plugin running, which a registration asks;
/// a plugin that starts later is told on its start ([`started`]).
fn serving(id: &str) -> bool {
    harness_plugins::running(id) || vendetta_base::harnesses::in_process()
}

fn harnesses() -> Vec<String> {
    vendetta_base::harnesses::known()
        .iter()
        .map(|harness| harness.id().to_string())
        .collect()
}

/// Targets already held whose revision moved: their sessions reload.
fn moved_targets(
    held: &BTreeMap<String, (PathBuf, Content)>,
    next: &BTreeMap<String, (PathBuf, Content)>,
) -> Vec<(String, PathBuf, Content)> {
    next.iter()
        .filter_map(|(id, (dir, content))| {
            let was = held.get(id)?.1.revision?;
            let now = content.revision.filter(|now| *now != was)?;
            Some((
                id.clone(),
                dir.clone(),
                Content {
                    revision: Some(now),
                    ..content.clone()
                },
            ))
        })
        .collect()
}

/// The tools plugin reported these targets and folders: every running
/// harness registers them, and removes the ones that are gone. Returns at
/// once; the calls run as jobs, each bounded by its own deadline.
pub fn desired(targets: Vec<(String, PathBuf, Content)>) {
    let moved: Vec<(String, PathBuf, Content)>;
    {
        let mut held = DESIRED.lock().unwrap();
        let next: BTreeMap<String, (PathBuf, Content)> = targets
            .into_iter()
            .map(|(id, dir, content)| (id, (dir, content)))
            .collect();
        if *held == next {
            return;
        }
        moved = moved_targets(&held, &next);
        *held = next;
    }
    for harness in harnesses() {
        let moved = moved.clone();
        apply_later_then(harness, moved);
    }
}

/// Tells each registered harness's running sessions that `target`'s folder
/// changed (`tools_reload`), and notes once per session those that must be
/// restarted.
fn reload(id: &str, moved: &[(String, PathBuf, Content)]) {
    for (target, dir, content) in moved {
        let registered = DONE
            .lock()
            .unwrap()
            .get(&(id.to_owned(), target.clone()))
            .is_some_and(|outcome| outcome.state == "registered");
        if !registered {
            continue;
        }
        let request = ReloadRequest {
            target: target.clone(),
            dir: dir.clone(),
            revision: content.revision.unwrap_or_default(),
            skills: content.skills.clone(),
            gateway: content.gateway,
        };
        let answer = harness_link::link(id).and_then(|link| link.get().tools_reload(&request));
        match answer {
            Ok(done) => restart_notes(done.sessions.iter().filter_map(|session| {
                (session.state == "restart").then_some(session.conversation_key.as_str())
            })),
            Err(error) if format!("{error:#}").starts_with("unsupported") => {}
            Err(error) => eprintln!("tools: {id} could not reload {target}: {error:#}"),
        }
    }
}

/// Each conversation of `keys` is told, once, to restart.
fn restart_notes<'a>(keys: impl Iterator<Item = &'a str>) {
    for key in keys {
        let first = {
            let mut told = TOLD.lock().unwrap();
            if told.len() >= MOST_TOLD {
                told.clear();
            }
            told.insert(key.to_owned())
        };
        if first {
            super::annotations::worker_note(key, "Restart this conversation to pick up new tools");
        }
    }
}

/// Harness `id`'s plugin started: it registers every target again, which it
/// cannot have kept if it was started after the report.
pub fn started(id: &str) {
    apply_later(id.to_owned());
}

fn apply_later(harness: String) {
    apply_later_then(harness, Vec::new());
}

/// Registers, then reloads what `moved` names.
fn apply_later_then(harness: String, moved: Vec<(String, PathBuf, Content)>) {
    let name = harness.clone();
    if !harness_link::later(move || {
        apply(&harness);
        reload(&harness, &moved);
    }) {
        eprintln!("tools: {name}'s registration waits: the harness calls are busy");
    }
}

/// Brings harness `id` to the targets as they are: registers each folder, and
/// removes the registration of a target that left or whose folder is gone.
fn apply(id: &str) {
    if !serving(id) {
        return;
    }
    let desired: BTreeMap<String, PathBuf> = DESIRED
        .lock()
        .unwrap()
        .iter()
        .map(|(id, (dir, _))| (id.clone(), dir.clone()))
        .collect();
    let held: Vec<(String, Outcome)> = DONE
        .lock()
        .unwrap()
        .iter()
        .filter(|((harness, _), _)| harness == id)
        .map(|((_, target), outcome)| (target.clone(), outcome.clone()))
        .collect();
    let mut calls: Vec<RegisterRequest> = Vec::new();
    for (target, dir) in &desired {
        calls.push(RegisterRequest {
            target: target.clone(),
            dir: dir.clone(),
            // A listed target whose folder is missing is not there yet.
            gone: false,
        });
    }
    for (target, outcome) in &held {
        if !desired.contains_key(target) {
            calls.push(RegisterRequest {
                target: target.clone(),
                dir: outcome.dir.clone(),
                gone: true,
            });
        }
    }
    for request in calls {
        let outcome = register(id, &request);
        let key = (id.to_owned(), request.target.clone());
        let mut done = DONE.lock().unwrap();
        // A target that left the report shows nowhere.
        if request.gone && outcome.state != "error" {
            done.remove(&key);
        } else {
            done.insert(key, outcome);
        }
    }
}

fn register(id: &str, request: &RegisterRequest) -> Outcome {
    let mut outcome = Outcome {
        harness: id.to_owned(),
        target: request.target.clone(),
        dir: request.dir.clone(),
        state: "registered",
        how: String::new(),
        paths: Vec::new(),
        error: String::new(),
        clashes: Vec::new(),
    };
    let answer: Result<Registered> =
        harness_link::link(id).and_then(|link| link.get().tools_register(request));
    match answer {
        Ok(done) => {
            outcome.how = done.how;
            outcome.paths = done
                .paths
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            outcome.clashes = done.clashes;
        }
        Err(error) if format!("{error:#}").starts_with("unsupported") => {
            outcome.state = "unsupported";
        }
        Err(error) => {
            outcome.state = "error";
            outcome.error = format!("{error:#}");
            eprintln!(
                "tools: {id} could not register {}: {error:#}",
                request.target
            );
        }
    }
    outcome
}

/// Each harness's registration of each target, for `vendetta tools status`.
pub fn status() -> Vec<Outcome> {
    DONE.lock().unwrap().values().cloned().collect()
}

/// `tools_import` of `harness`, or of every running harness; each answers
/// itself or `{"error": …}`, so one broken config hides no other.
pub fn import(harness: Option<&str>, request: &ImportRequest) -> Result<Map<String, Value>> {
    let ids: Vec<String> = match harness {
        Some(id) => {
            ensure!(
                vendetta_base::harnesses::get(id).is_some(),
                "Unknown harness: {id}"
            );
            vec![id.to_owned()]
        }
        None => harnesses().into_iter().filter(|id| serving(id)).collect(),
    };
    let mut results = Map::new();
    for id in ids {
        let answer: Result<Imported> =
            harness_link::link(&id).and_then(|link| link.get().tools_import(request));
        results.insert(
            id,
            match answer {
                Ok(answer) => serde_json::to_value(answer)?,
                Err(error) => json!({"error": format!("{error:#}")}),
            },
        );
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_told_to_restart_is_told_once_and_not_again_for_a_later_revision() {
        let key = "ht-restart-once-conversation";
        let texts = || {
            super::super::annotations::notes()
                .notes
                .iter()
                .filter(|note| note.conversation_key == key)
                .count()
        };
        restart_notes([key].into_iter());
        assert_eq!(texts(), 1);
        restart_notes([key, key].into_iter());
        assert_eq!(texts(), 1, "told again for a later revision");
        restart_notes(["ht-restart-another"].into_iter());
        assert_eq!(texts(), 1);
    }

    #[test]
    fn keeping_last_revision_while_missing_reloads_once_when_fetched() {
        let dir = PathBuf::from("/run/vendetta-tools/shared");
        let entry = |rev: u64, skills: &str| {
            BTreeMap::from([(
                "sandbox:demo".to_owned(),
                (
                    dir.clone(),
                    Content {
                        revision: Some(rev),
                        skills: skills.to_owned(),
                        gateway: false,
                    },
                ),
            )])
        };
        let initial = entry(10, "sha256:one");
        // While the new skill is missing, the reported revision stays 10: no reload yet.
        let while_missing = entry(10, "sha256:one");
        assert!(moved_targets(&initial, &while_missing).is_empty());
        // Once fetched, the revision moves 10 -> 20: one reload.
        let fetched = entry(20, "sha256:both");
        let moved = moved_targets(&while_missing, &fetched);
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].0, "sandbox:demo");
        assert_eq!(moved[0].2.revision, Some(20));
        assert_eq!(moved[0].2.skills, "sha256:both");
    }
}
