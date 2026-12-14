//! The Usage page (docs/usage.md): shows every provider's limits and quotas
//! (Claude, Antigravity, Codex, omp), proxy login shares per person/sandbox, and
//! top agent consumers now and today grouped by project and team.

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{Value, json};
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
const AGY_RETRY_WAIT: Duration = Duration::from_secs(3);
const AGY_MAX_RETRIES: u8 = 3;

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
    pending: Mutex<collect::CollectScope>,
    signal: Condvar,
}

impl Wake {
    fn new() -> Self {
        Self {
            pending: Mutex::new(collect::CollectScope::all()),
            signal: Condvar::new(),
        }
    }

    fn trigger(&self, scope: collect::CollectScope) {
        if !scope.any() {
            return;
        }
        self.pending.lock().unwrap().merge(scope);
        self.signal.notify_one();
    }

    fn wait_or_timeout(&self, timeout: Duration) {
        let guard = self.pending.lock().unwrap();
        if !guard.any() {
            let _ = self.signal.wait_timeout(guard, timeout);
        }
    }

    fn take(&self) -> Option<collect::CollectScope> {
        let mut guard = self.pending.lock().unwrap();
        guard.any().then(|| std::mem::take(&mut *guard))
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

#[derive(Default)]
struct Published {
    page: Option<Value>,
    as_of_ms: i64,
    nav: page::Nav,
}

fn collector_loop(reads: Client, wake: Arc<Wake>, shared: Arc<SharedState>) {
    let heartbeat = Heartbeat::new("usage: worker reads", Duration::from_secs(120));
    let mut state = collect::CollectorState::default();
    let recheck = recheck_every();
    let mut last_read = Instant::now() - recheck;
    let mut agy_retries: u8 = 0;
    let mut last_agy_check = Instant::now();
    loop {
        heartbeat.beat();
        if reads.closed() {
            return;
        }
        let woken = wake.take();
        let agy_retry = state.agy_running
            && state.agy_limits.is_empty()
            && agy_retries < AGY_MAX_RETRIES
            && last_agy_check.elapsed() >= AGY_RETRY_WAIT;
        let scope = if let Some(scope) = woken {
            if scope.harnesses || (scope.agents && scope.people && scope.proxy) {
                agy_retries = 0;
            }
            Some(scope)
        } else if last_read.elapsed() >= recheck {
            Some(collect::CollectScope {
                agents: true,
                agy_quota: state.agy_running,
                ..Default::default()
            })
        } else if agy_retry {
            agy_retries += 1;
            Some(collect::CollectScope {
                agy_quota: true,
                ..Default::default()
            })
        } else {
            None
        };
        if let Some(scope) = scope {
            if scope.agents {
                last_read = Instant::now();
            }
            if scope.agy_quota || scope.harnesses {
                last_agy_check = Instant::now();
            }
            let snapshot =
                collect::collect(&reads, &mut state, scope, vendetta_protocol::now_ms_i64());
            if !state.agy_limits.is_empty() || !state.agy_running {
                agy_retries = 0;
            }
            *shared.snapshot.lock().unwrap() = Some(snapshot);
            shared.changed.store(true, Ordering::Release);
            // Enforce a minimum settle interval after a burst of events.
            std::thread::sleep(SETTLE);
            continue;
        }
        let mut wait = recheck
            .saturating_sub(last_read.elapsed())
            .min(Duration::from_secs(5));
        if state.agy_running && state.agy_limits.is_empty() && agy_retries < AGY_MAX_RETRIES {
            wait = wait.min(AGY_RETRY_WAIT.saturating_sub(last_agy_check.elapsed()));
        }
        wake.wait_or_timeout(wait.max(Duration::from_millis(50)));
    }
}

fn next_page(snapshot: &model::UsageSnapshot, published: &Published) -> Option<Value> {
    if let Some(prev) = &published.page {
        let mut probe_snap = snapshot.clone();
        probe_snap.as_of_ms = published.as_of_ms;
        if page::build(&probe_snap, published.as_of_ms) == *prev {
            return None;
        }
    }
    let built = page::build(snapshot, snapshot.as_of_ms);
    (published.page.as_ref() != Some(&built)).then_some(built)
}

fn publish(
    client: &Client,
    snapshot: &model::UsageSnapshot,
    published: &mut Published,
) -> Result<()> {
    if let Some(built) = next_page(snapshot, published) {
        client.call_timeout("ui_set_page", built.clone(), CALL_TIME)?;
        published.page = Some(built);
        published.as_of_ms = snapshot.as_of_ms;
    }
    if let Some(entry) = published.nav.next(snapshot, Instant::now()) {
        client.call_timeout(
            "ui_set_contributions",
            json!({"contributions": [entry]}),
            CALL_TIME,
        )?;
    }
    Ok(())
}

fn event_scope(event: &Event) -> collect::CollectScope {
    match event {
        Event::Agents | Event::History | Event::Teams | Event::Projects => collect::CollectScope {
            agents: true,
            ..Default::default()
        },
        Event::Harnesses => collect::CollectScope {
            harnesses: true,
            agents: true,
            agy_quota: true,
            ..Default::default()
        },
        Event::People | Event::Sharing => collect::CollectScope {
            people: true,
            proxy: true,
            ..Default::default()
        },
        Event::Sandboxes => collect::CollectScope {
            agents: true,
            people: true,
            proxy: true,
            ..Default::default()
        },
        Event::ProxyTargets | Event::Coordinator => collect::CollectScope {
            proxy: true,
            ..Default::default()
        },
        Event::Resync => collect::CollectScope::all(),
        _ => collect::CollectScope::default(),
    }
}

fn handle_event(client: &Client, event: Event) -> collect::CollectScope {
    if let Event::UiCall { call, plugin } = &event
        && plugin == ID
    {
        if let Ok(taken) = client.call_timeout("ui_take", json!({"call": call}), CALL_TIME) {
            let mut scope = collect::CollectScope::default();
            let reply = match taken["action"].as_str() {
                Some("refresh") => {
                    scope = collect::CollectScope::all();
                    json!({"call": call, "result": {"notice": "Refreshing"}})
                }
                _ => json!({"call": call, "error": "Unknown action"}),
            };
            let _ = client.call_timeout("ui_reply", reply, CALL_TIME);
            return scope;
        }
        return collect::CollectScope::default();
    }
    event_scope(&event)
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
        Topic::History,
        Topic::Teams,
        Topic::Projects,
        Topic::Proxy,
        Topic::People,
        Topic::Sharing,
        Topic::Sandboxes,
        Topic::Coordinator,
        Topic::Harnesses,
        Topic::UiCalls,
        Topic::Resync,
    ])?;

    let wake = Arc::new(Wake::new());
    let shared = Arc::new(SharedState::default());

    // Publish an initial fast snapshot from local non-secret caches right away
    // so `ui_page` is valid before the first worker scan finishes.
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
    let mut published = Published::default();
    publish(&client, &initial, &mut published)?;
    client.call("report_health", json!({"state": "running"}))?;

    {
        let reads = Client::from_env(ID)?;
        let wake = wake.clone();
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("usage-reads".into())
            .spawn(move || collector_loop(reads, wake, shared))?;
    }

    let heartbeat = Heartbeat::new(ID, Duration::from_secs(120));
    while heartbeat.running(&client)? {
        if let Some(first) = client.next_event(Duration::from_millis(250))? {
            let mut scope = collect::CollectScope::default();
            for event in std::iter::once(first).chain(client.drain_events()?) {
                scope.merge(handle_event(&client, event));
            }
            wake.trigger(scope);
        }
        if shared.changed.swap(false, Ordering::AcqRel) {
            let snapshot = shared.snapshot.lock().unwrap().clone();
            if let Some(snapshot) = snapshot {
                publish(&client, &snapshot, &mut published)?;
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

    #[test]
    fn event_scopes_ignore_transcripts_and_isolate_people_and_proxy() {
        assert!(
            !event_scope(&Event::Transcript {
                process_key: "p1".into()
            })
            .any()
        );
        assert_eq!(
            event_scope(&Event::Agents),
            collect::CollectScope {
                agents: true,
                ..Default::default()
            }
        );
        assert_eq!(
            event_scope(&Event::People),
            collect::CollectScope {
                people: true,
                proxy: true,
                ..Default::default()
            }
        );
        assert_eq!(
            event_scope(&Event::ProxyTargets),
            collect::CollectScope {
                proxy: true,
                ..Default::default()
            }
        );
        assert_eq!(
            event_scope(&Event::Coordinator),
            collect::CollectScope {
                proxy: true,
                ..Default::default()
            }
        );
        assert_eq!(event_scope(&Event::Resync), collect::CollectScope::all());
    }

    #[test]
    fn next_page_skips_unchanged_and_sub_rounding_token_deltas() {
        let mut snap = page::tests::sample_snapshot();
        let mut published = Published::default();
        let first = next_page(&snap, &published).expect("initial page publishes");
        published.page = Some(first);
        published.as_of_ms = snap.as_of_ms;

        // Advancing time without changing content does not republish.
        snap.as_of_ms += 120_000;
        assert!(next_page(&snap, &published).is_none());

        // Small token increment within the same rounded 1k bucket does not republish.
        snap.agents[1].session.as_mut().unwrap().input += 50;
        assert!(next_page(&snap, &published).is_none());

        // Crossing a rounded bucket publishes with the new timestamp.
        snap.agents[1].session.as_mut().unwrap().input += 5_000;
        assert!(next_page(&snap, &published).is_some());
    }
}
