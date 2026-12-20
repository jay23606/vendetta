//! Claude sessions kept in step with the folder a target registered
//! (`tools_reload`, docs/protocol.md, "Harness tools"): a change to the
//! folder's skills reloads each idle session's plugins; new or removed
//! servers are taken up only by the sessions that predate them, each once
//! idle, as [`reloader`] says. It marks a session that waits with the
//! `reload_pending` annotation and writes each chat's note with
//! `agent_note`. It runs wherever this plugin does: on the host, and in a
//! sandbox's own worker.
mod reloader;

use anyhow::Result;
use reloader::{CONFIRM, REFUSALS, Reloader, SETTLED, Session};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use vendetta_harness::wire::{ReloadSession, Reloaded};
use vendetta_protocol::{Client, Heartbeat};

/// The harness whose sessions it reloads.
const PROVIDER: &str = "claude";
/// How often the pass runs; `VENDETTA_TEST_SHARED_TICK_MS` in a test.
const TICK: Duration = Duration::from_secs(2);
/// Reloads one pass sends, each bounded by `SEND`: the pass stays well within
/// its heartbeat.
const PER_PASS: usize = 6;
const SEND: Duration = Duration::from_secs(20);
const HUNG: Duration = Duration::from_secs(300);

/// What this plugin holds while it runs.
#[derive(Default)]
struct State {
    reloader: Reloader,
    /// The conversations annotated `reload_pending` now.
    annotated: BTreeSet<String>,
    /// The registered folder whose changes it follows.
    dir: Option<PathBuf>,
}

struct Shared {
    client: Client,
    state: Mutex<State>,
    kept_path: PathBuf,
}

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();

/// Starts the pass beside the harness; any failure ends the plugin, for its
/// supervisor to restart.
pub fn start() {
    let spawned = std::thread::Builder::new()
        .name("claude-reload".into())
        .spawn(|| {
            if let Err(error) = run() {
                eprintln!("vendetta-harness-claude: reloads: {error:#}");
                std::process::exit(1);
            }
        });
    if let Err(error) = spawned {
        eprintln!("vendetta-harness-claude: reloads: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let kept_path = vendetta_protocol::state_directory().join("harness-claude/shared-reload.json");
    let mut state = State::default();
    state.reloader.kept = reloader::load(&kept_path);
    let shared = Arc::new(Shared {
        client: Client::from_env("harness-claude-reload")?,
        state: Mutex::new(state),
        kept_path,
    });
    let _ = SHARED.set(shared.clone());
    let heartbeat = Heartbeat::new("Claude reloads", HUNG);
    let tick = vendetta_protocol::timer("SHARED_TICK", TICK);
    loop {
        heartbeat.beat();
        anyhow::ensure!(!shared.client.closed(), "Control connection closed");
        std::thread::sleep(tick);
        if let Err(error) = pass(&shared) {
            eprintln!("vendetta-harness-claude: reloads: {error:#}");
        }
        hand_on(&shared);
    }
}

/// `tools_reload` for target folder `dir`: the sessions that predate its
/// skills or servers reload once idle (named `pending`, or `reloading` while
/// one is on its way). A session the reload cannot reach is noted to restart
/// once, by this plugin.
pub fn reload(dir: &std::path::Path) -> Result<Reloaded> {
    let Some(shared) = SHARED.get() else {
        return Ok(Reloaded::default());
    };
    shared.state.lock().unwrap().dir = Some(dir.to_owned());
    let Some((current, modified)) = reloader::digests(dir) else {
        return Ok(Reloaded {
            needed: false,
            sessions: Vec::new(),
        });
    };
    let live = live(shared)?;
    let mut state = shared.state.lock().unwrap();
    let sessions = state
        .reloader
        .ask(&current, modified, &live, None, |session| {
            helper(shared, (&session.provider, session.pid, &session.start)).is_some()
        });
    // A session that must restart was noted once by the reloader; it is not named.
    let sessions = sessions
        .iter()
        .filter_map(|session| {
            Some(ReloadSession {
                conversation_key: session["conversation_key"].as_str()?.to_owned(),
                state: match session["state"].as_str()? {
                    "reloading" => "reloading",
                    "pending" => "pending",
                    _ => return None,
                }
                .to_owned(),
            })
        })
        .collect::<Vec<_>>();
    Ok(Reloaded {
        needed: !sessions.is_empty(),
        sessions,
    })
}

fn live(shared: &Shared) -> Result<Vec<Session>> {
    let listed = shared
        .client
        .call_timeout("list_agents", json!({}), Duration::from_secs(20))?;
    Ok(reloader::sessions(&listed, PROVIDER))
}

fn helper(_shared: &Shared, session_or: (&str, u32, &str)) -> Option<String> {
    reloader::helper(
        &vendetta_protocol::records_directory(),
        session_or.0,
        session_or.1,
        session_or.2,
    )
}

/// One pass over the registered folder.
fn pass(shared: &Shared) -> Result<()> {
    let Some(dir) = shared.state.lock().unwrap().dir.clone() else {
        return Ok(());
    };
    let Some((current, modified)) = reloader::digests(&dir) else {
        return Ok(());
    };
    let live = live(shared)?;
    let mut work = Vec::new();
    {
        let mut state = shared.state.lock().unwrap();
        let reloader = &mut state.reloader;
        reloader.observe(&current, modified, &live);
        reloader.retain(&live);
        let since = reloader.kept.mcp_since_ms;
        let stale = live
            .iter()
            .filter(|session| reloader.stale(session, &current, since))
            .count();
        reloader.stale = stale;
        let settled = vendetta_protocol::timer("SHARED_SETTLED", SETTLED);
        for session in &live {
            let Some(pending) = reloader.pending.get_mut(&session.process_key) else {
                continue;
            };
            pending.id = session.id.clone();
            if !session.idle {
                pending.idle_since = None;
                continue;
            }
            let since = *pending.idle_since.get_or_insert_with(Instant::now);
            if pending.dispatched.is_none() && since.elapsed() >= settled && work.len() < PER_PASS {
                work.push((session.process_key.clone(), pending.clone()));
            }
        }
    }
    for (key, pending) in work {
        let before = helper(shared, (&pending.provider, pending.pid, &pending.start));
        // No Mod connection: nothing can reload it in place.
        if before.is_none() {
            shared
                .state
                .lock()
                .unwrap()
                .reloader
                .give_up(&key, &current.mcp);
            continue;
        }
        let text = if pending.force {
            "/reload-plugins --force"
        } else {
            "/reload-plugins"
        };
        let sent = shared.client.call_timeout(
            "send_message",
            json!({"id": pending.id, "text": text, "require_idle": true}),
            SEND,
        );
        let mut state = shared.state.lock().unwrap();
        let reloader = &mut state.reloader;
        let Some(entry) = reloader.pending.get_mut(&key) else {
            continue;
        };
        match sent {
            // Refused before it went out: waits for idle again, until it has
            // been refused too often while reading idle.
            Ok(receipt) if receipt["submitted"] != true => {
                entry.idle_since = None;
                entry.refusals += 1;
                if entry.refusals >= REFUSALS {
                    eprintln!(
                        "vendetta-harness-claude: the reload of {key} was refused {REFUSALS} times"
                    );
                    reloader.give_up(&key, &current.mcp);
                }
            }
            // Out, or uncertain: the plugin reload restarts the Mod, whose
            // reply is lost with it. Never sent again; the Mod confirms it.
            _ => entry.dispatched = Some((Instant::now(), before)),
        }
    }
    // Confirmations: the Mod registered again after the command.
    let mut state = shared.state.lock().unwrap();
    let reloader = &mut state.reloader;
    let mut done = Vec::new();
    for (key, pending) in &reloader.pending {
        let Some((at, before)) = &pending.dispatched else {
            continue;
        };
        let now = helper(shared, (&pending.provider, pending.pid, &pending.start));
        if now.is_some() && now != *before {
            done.push((key.clone(), true));
        } else if at.elapsed() >= CONFIRM {
            done.push((key.clone(), false));
        }
    }
    for (key, confirmed) in done {
        if !confirmed {
            eprintln!(
                "vendetta-harness-claude: the reload of {key} was not confirmed; it is not sent again"
            );
            reloader.give_up(&key, &current.mcp);
            continue;
        }
        let Some(pending) = reloader.pending.remove(&key) else {
            continue;
        };
        if pending.force {
            reloader
                .kept
                .loaded
                .insert(key.clone(), current.mcp.clone());
            let from = pending.from.unwrap_or_else(|| "the admin".into());
            reloader.note(
                &pending.conversation_key,
                &format!("Reloaded to pick up new tools from {from}"),
            );
        }
    }
    Ok(())
}

/// Hands the worker what changed: `reload_pending` on the sessions waiting
/// for the admin's reload, new notes, and what is kept across a restart.
fn hand_on(shared: &Shared) {
    let (marks, notes, kept) =
        {
            let mut state = shared.state.lock().unwrap();
            let forced = state.reloader.forced();
            let mut marks: Vec<Value> = forced
                .difference(&state.annotated)
                .map(|key| json!({"conversation_key": key, "key": "reload_pending", "value": true}))
                .collect();
            marks.extend(state.annotated.difference(&forced).map(
                |key| json!({"conversation_key": key, "key": "reload_pending", "value": null}),
            ));
            let notes = std::mem::take(&mut state.reloader.outbox);
            (marks, notes, state.reloader.kept.clone())
        };
    if !marks.is_empty() {
        match shared
            .client
            .call("annotate_agents", json!({"set": marks.clone()}))
        {
            Ok(_) => {
                let mut state = shared.state.lock().unwrap();
                for mark in &marks {
                    let key = mark["conversation_key"].as_str().unwrap_or_default();
                    if mark["value"].is_null() {
                        state.annotated.remove(key);
                    } else {
                        state.annotated.insert(key.to_owned());
                    }
                }
            }
            Err(error) => eprintln!("vendetta-harness-claude: reload_pending: {error:#}"),
        }
    }
    for (key, text) in notes {
        // A note is written once; one the worker refused is not retried.
        if let Err(error) = shared
            .client
            .call("agent_note", json!({"conversation_key": key, "text": text}))
        {
            eprintln!("vendetta-harness-claude: a chat's note: {error:#}");
        }
    }
    if let Err(error) = save_if_changed(shared, &kept) {
        eprintln!("vendetta-harness-claude: keep the reloads: {error:#}");
    }
}

fn save_if_changed(shared: &Shared, kept: &reloader::Kept) -> Result<()> {
    static SAVED: Mutex<Option<reloader::Kept>> = Mutex::new(None);
    let mut saved = SAVED.lock().unwrap();
    if saved.as_ref() == Some(kept) {
        return Ok(());
    }
    reloader::save(&shared.kept_path, kept)?;
    *saved = Some(kept.clone());
    Ok(())
}
