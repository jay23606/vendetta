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
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};
use vendetta_harness::wire::{ImportRequest, Imported, RegisterRequest, Registered, Skipped};

/// The folder of each target now (`host`, `sandbox:NAME`, `person:NAME`).
static DESIRED: Mutex<BTreeMap<String, PathBuf>> = Mutex::new(BTreeMap::new());
/// What each harness did with each target, as `vendetta tools status` shows.
static DONE: Mutex<BTreeMap<(String, String), Outcome>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Outcome {
    pub harness: String,
    pub target: String,
    pub dir: PathBuf,
    /// `registered`, `removed` (its folder is gone), `unsupported`, or `error`.
    pub state: &'static str,
    /// How the harness loads the folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub how: String,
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

/// The tools plugin reported these targets and folders: every running
/// harness registers them, and removes the ones that are gone. Returns at
/// once; the calls run as jobs, each bounded by its own deadline.
pub fn desired(targets: Vec<(String, PathBuf)>) {
    {
        let mut held = DESIRED.lock().unwrap();
        let next: BTreeMap<String, PathBuf> = targets.into_iter().collect();
        if *held == next {
            return;
        }
        *held = next;
    }
    for harness in harnesses() {
        apply_later(harness);
    }
}

/// Harness `id`'s plugin started: it registers every target again, which it
/// cannot have kept if it was started after the report.
pub fn started(id: &str) {
    apply_later(id.to_owned());
}

fn apply_later(harness: String) {
    let name = harness.clone();
    if !harness_link::later(move || apply(&harness)) {
        eprintln!("tools: {name}'s registration waits: the harness calls are busy");
    }
}

/// Brings harness `id` to the targets as they are: registers each folder, and
/// removes the registration of a target that left or whose folder is gone.
fn apply(id: &str) {
    if !serving(id) {
        return;
    }
    let desired = DESIRED.lock().unwrap().clone();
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
            gone: !dir.exists(),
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
        // A target not wanted any more shows nowhere; one whose folder is gone
        // shows as removed.
        if request.gone && outcome.state != "error" && !desired.contains_key(&request.target) {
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
        error: String::new(),
        clashes: Vec::new(),
    };
    let answer: Result<Registered> =
        harness_link::link(id).and_then(|link| link.get().tools_register(request));
    match answer {
        Ok(done) => {
            outcome.how = done.how;
            outcome.clashes = done.clashes;
            if request.gone {
                outcome.state = "removed";
            }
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
