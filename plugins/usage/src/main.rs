//! The Usage page (docs/usage.md): shows every provider's limits and quotas
//! (Claude, Antigravity, Codex, omp), proxy login shares per person/sandbox, and
//! top agent consumers now and today grouped by project and team.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::json;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use vendetta_protocol::{Client, Event, Heartbeat, Topic};
use vendetta_ui_common::plugin::plugin_table;

mod collect;
mod format;
mod model;
mod page;

const ID: &str = "usage";
const CALL_TIME: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(500);

fn recheck_every() -> Duration {
    vendetta_protocol::timer("USAGE_RECHECK", Duration::from_secs(60))
}

/// The apps' Usage page: provider limits, quotas, shared login shares, and top token consumers.
#[derive(Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(rename = "enabled", default)]
    #[schemars(skip)]
    _enabled: Option<bool>,
}

fn main() {
    vendetta_protocol::run_main("vendetta-usage", run);
}

struct Wake {
    dirty: Mutex<bool>,
    signal: Condvar,
}

impl Wake {
    fn new() -> Self {
        Self {
            dirty: Mutex::new(true),
            signal: Condvar::new(),
        }
    }

    fn trigger(&self) {
        *self.dirty.lock().unwrap() = true;
        self.signal.notify_one();
    }

    fn wait_or_timeout(&self, timeout: Duration) {
        let guard = self.dirty.lock().unwrap();
        if !*guard {
            let _ = self.signal.wait_timeout(guard, timeout);
        }
    }

    fn take(&self) -> bool {
        let mut guard = self.dirty.lock().unwrap();
        std::mem::take(&mut *guard)
    }
}

struct SharedState {
    snapshot: Mutex<Option<model::UsageSnapshot>>,
    changed: AtomicBool,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            snapshot: Mutex::new(None),
            changed: AtomicBool::new(false),
        }
    }
}

fn collector_loop(
    reads: Client,
    wake: Arc<Wake>,
    agy_probe: Arc<collect::AgyProbe>,
    shared: Arc<SharedState>,
) {
    let heartbeat = Heartbeat::new("usage: worker reads", Duration::from_secs(120));
    let mut state = collect::CollectorState::default();
    let recheck = recheck_every();
    let mut last_read = Instant::now() - recheck;
    loop {
        heartbeat.beat();
        if reads.closed() {
            return;
        }
        let woken = wake.take();
        let due = woken || last_read.elapsed() >= recheck;
        if due {
            last_read = Instant::now();
            let wake_agy = wake.clone();
            agy_probe.maybe_refresh(false, Arc::new(move || wake_agy.trigger()));
            let snapshot = collect::collect(
                &reads,
                &mut state,
                &agy_probe,
                vendetta_protocol::now_ms_i64(),
            );
            *shared.snapshot.lock().unwrap() = Some(snapshot);
            shared.changed.store(true, Ordering::Release);
            // Enforce a minimum settle interval after a burst of events.
            std::thread::sleep(SETTLE);
            continue;
        }
        let wait = recheck
            .saturating_sub(last_read.elapsed())
            .min(Duration::from_secs(5));
        wake.wait_or_timeout(wait);
    }
}

fn publish(client: &Client, snapshot: &model::UsageSnapshot, nav: &mut page::Nav) -> Result<()> {
    let built = page::build(snapshot, vendetta_protocol::now_ms_i64());
    client.call_timeout("ui_set_page", built, CALL_TIME)?;
    if let Some(entry) = nav.next(snapshot, Instant::now()) {
        client.call_timeout(
            "ui_set_contributions",
            json!({"contributions": [entry]}),
            CALL_TIME,
        )?;
    }
    Ok(())
}

fn run() -> Result<()> {
    let explicit = vendetta_ui_common::plugin::config_flag(
        "vendetta-usage",
        env!("CARGO_PKG_VERSION"),
        "The Vendetta apps' Usage page; started by the notification worker",
    );
    vendetta_protocol::supervise()?;
    let config = plugin_table::<Settings>(explicit.as_deref(), ID)?;
    config.settings.context("Configure [plugins.usage]")?;
    let client = Client::from_env(ID)?;
    client.subscribe(&[
        Topic::Agents,
        Topic::Transcripts,
        Topic::History,
        Topic::Teams,
        Topic::Projects,
        Topic::Proxy,
        Topic::People,
        Topic::Sharing,
        Topic::Sandboxes,
        Topic::Harnesses,
        Topic::UiCalls,
        Topic::Resync,
    ])?;

    let wake = Arc::new(Wake::new());
    let agy_probe = Arc::new(collect::AgyProbe::default());
    let shared = Arc::new(SharedState::default());

    // Publish an initial fast snapshot from local non-secret caches right away
    // so `ui_page` is valid before the first worker/agy scan finishes.
    let mut initial = model::UsageSnapshot {
        as_of_ms: vendetta_protocol::now_ms_i64(),
        ..model::UsageSnapshot::default()
    };
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from);
    initial.claude_accounts =
        collect::read_claude_local(home.as_deref(), claude_dir.as_deref(), initial.as_of_ms);
    initial.omp_accounts = collect::read_omp_limits(
        &vendetta_protocol::state_directory().join("omp-limits.json"),
        initial.as_of_ms,
    );
    let mut nav = page::Nav::default();
    publish(&client, &initial, &mut nav)?;
    client.call("report_health", json!({"state": "running"}))?;

    {
        let reads = Client::from_env(ID)?;
        let wake = wake.clone();
        let agy_probe = agy_probe.clone();
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("usage-reads".into())
            .spawn(move || collector_loop(reads, wake, agy_probe, shared))?;
    }

    let heartbeat = Heartbeat::new(ID, Duration::from_secs(120));
    while heartbeat.running(&client)? {
        if let Some(event) = client.next_event(Duration::from_millis(250))? {
            let mut should_wake = false;
            match event {
                Event::UiCall { call, plugin } if plugin == ID => {
                    if let Ok(taken) =
                        client.call_timeout("ui_take", json!({"call": call}), CALL_TIME)
                    {
                        let reply = match taken["action"].as_str() {
                            Some("refresh") => {
                                let wake_agy = wake.clone();
                                agy_probe.maybe_refresh(true, Arc::new(move || wake_agy.trigger()));
                                should_wake = true;
                                json!({"call": call, "result": {"notice": "Refreshing"}})
                            }
                            _ => json!({"call": call, "error": "Unknown action"}),
                        };
                        let _ = client.call_timeout("ui_reply", reply, CALL_TIME);
                    }
                }
                Event::Agents
                | Event::Transcript { .. }
                | Event::History
                | Event::Teams
                | Event::Projects
                | Event::ProxyTargets
                | Event::People
                | Event::Sharing
                | Event::Sandboxes
                | Event::Harnesses
                | Event::Resync => {
                    should_wake = true;
                }
                _ => {}
            }
            for extra in client.drain_events()? {
                match extra {
                    Event::UiCall { call, plugin } if plugin == ID => {
                        if let Ok(taken) =
                            client.call_timeout("ui_take", json!({"call": call}), CALL_TIME)
                        {
                            let reply = match taken["action"].as_str() {
                                Some("refresh") => {
                                    let wake_agy = wake.clone();
                                    agy_probe
                                        .maybe_refresh(true, Arc::new(move || wake_agy.trigger()));
                                    should_wake = true;
                                    json!({"call": call, "result": {"notice": "Refreshing"}})
                                }
                                _ => json!({"call": call, "error": "Unknown action"}),
                            };
                            let _ = client.call_timeout("ui_reply", reply, CALL_TIME);
                        }
                    }
                    Event::Agents
                    | Event::Transcript { .. }
                    | Event::History
                    | Event::Teams
                    | Event::Projects
                    | Event::ProxyTargets
                    | Event::People
                    | Event::Sharing
                    | Event::Sandboxes
                    | Event::Harnesses
                    | Event::Resync => {
                        should_wake = true;
                    }
                    _ => {}
                }
            }
            if should_wake {
                wake.trigger();
            }
        }
        if shared.changed.swap(false, Ordering::AcqRel) {
            let snapshot = shared.snapshot.lock().unwrap().clone();
            if let Some(snapshot) = snapshot {
                publish(&client, &snapshot, &mut nav)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_schema_is_current() {
        vendetta_protocol::plugin_settings::check_settings_schema::<Settings>(
            "usage",
            env!("CARGO_MANIFEST_DIR"),
        );
    }
}
