//! Data collection for the Usage plugin: reads worker state (`list_agents`,
//! `list_history`, `teams`, `agent_info`, `claude_login`, `people_overview`),
//! local non-secret caches (`.claude.json`, `omp-limits.json`), and `agy usage --json`
//! in a bounded background probe. Never reads, stores, or prints tokens,
//! credentials, email addresses, or prompts.

use crate::format;
use crate::model::{
    AccountSource, AgentConsumer, AgyTier, AgyUsage, ClaudeAccount, CodexUsage, ContextSummary,
    LimitWindow, LoginShare, OmpAccount, ProxySourceStatus, SourceState, TokenTotals,
    UsageSnapshot,
};
use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use vendetta_protocol::Client;

const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const INFO_CALL_TIMEOUT: Duration = Duration::from_secs(4);
const INFO_BUDGET: Duration = Duration::from_secs(12);
const MAX_INFO_CACHE: usize = 256;
const MAX_AGENTS_INFO: usize = 48;
const MAX_CLAUDE_JSON_BYTES: u64 = 16 * 1024 * 1024;
const AGY_EVERY: Duration = Duration::from_secs(300);
const AGY_MIN_GAP: Duration = Duration::from_secs(10);
const AGY_RUN_LIMIT: Duration = Duration::from_secs(20);
const AGY_MAX_OUTPUT: u64 = 1024 * 1024;

/// Cached `agent_info` for exited conversations, keyed by `(conversation_key, updated_ms)`.
#[derive(Default)]
pub struct CollectorState {
    exited_info: HashMap<(String, i64), Value>,
}

impl CollectorState {
    fn get_cached(&self, key: &str, updated_ms: i64) -> Option<&Value> {
        self.exited_info.get(&(key.to_owned(), updated_ms))
    }

    fn insert_cached(&mut self, key: String, updated_ms: i64, info: Value) {
        if self.exited_info.len() >= MAX_INFO_CACHE {
            self.exited_info.clear();
        }
        self.exited_info.insert((key, updated_ms), info);
    }
}

/// Shared background `agy usage --json` cache.
#[derive(Default)]
struct AgyCacheState {
    usage: AgyUsage,
    started: Option<Instant>,
    running: bool,
}

pub struct AgyProbe {
    state: Mutex<AgyCacheState>,
}

impl Default for AgyProbe {
    fn default() -> Self {
        Self {
            state: Mutex::new(AgyCacheState::default()),
        }
    }
}

impl AgyProbe {
    pub fn snapshot(&self) -> AgyUsage {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .usage
            .clone()
    }

    /// Starts a background `agy usage --json` read when due (or forced past [`AGY_MIN_GAP`]).
    /// Never blocks the caller or worker heartbeat.
    pub fn maybe_refresh(self: &Arc<Self>, force: bool, notify: Arc<dyn Fn() + Send + Sync>) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if guard.running {
            return;
        }
        let due = match guard.started {
            None => true,
            Some(at) if force => at.elapsed() >= AGY_MIN_GAP,
            Some(at) => at.elapsed() >= AGY_EVERY,
        };
        if !due {
            return;
        }
        guard.running = true;
        guard.started = Some(Instant::now());
        drop(guard);
        let probe = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("usage-agy-probe".into())
            .spawn(move || {
                let now_ms = vendetta_protocol::now_ms_i64();
                let result = run_agy_usage(now_ms);
                {
                    let mut guard = probe.state.lock().unwrap_or_else(|p| p.into_inner());
                    guard.running = false;
                    match result {
                        Ok(usage) => guard.usage = usage,
                        Err(note) => {
                            if guard.usage.tiers.is_empty() {
                                guard.usage.state = SourceState::Unavailable;
                            }
                            guard.usage.note = Some(note);
                        }
                    }
                }
                notify();
            });
        if spawned.is_err() {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard.running = false;
        }
    }
}

/// One-line sanitized string bounded to `max` chars.
fn one_line(text: &str, max: usize) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.chars().take(max).collect())
}

fn read_json_bounded(path: &Path, limit: u64) -> Option<Value> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn local_midnight_ms(now_ms: i64) -> i64 {
    Local
        .timestamp_millis_opt(now_ms)
        .single()
        .and_then(|dt| dt.date_naive().and_hms_opt(0, 0, 0))
        .and_then(|naive| Local.from_local_datetime(&naive).single())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(now_ms - 24 * 60 * 60 * 1000)
}

/// Collects a full snapshot using the worker control client, local caches, and `agy` probe.
pub fn collect(
    client: &Client,
    state: &mut CollectorState,
    agy_probe: &AgyProbe,
    now_ms: i64,
) -> UsageSnapshot {
    let agents_json = client
        .call_timeout("list_agents", json!({}), CALL_TIMEOUT)
        .unwrap_or_default();
    let history_json = client
        .call_timeout("list_history", json!({"limit": 256}), CALL_TIMEOUT)
        .unwrap_or_default();
    let teams_json = client
        .call_timeout("teams", json!({}), CALL_TIMEOUT)
        .unwrap_or_default();
    let claude_login_json = client
        .call_timeout("claude_login", json!({}), CALL_TIMEOUT)
        .ok();
    let people_overview_json = client
        .call_timeout("people_overview", json!({}), CALL_TIMEOUT)
        .ok();

    let today_start = local_midnight_ms(now_ms);
    let mut snapshot = assemble(
        &agents_json,
        &history_json,
        &teams_json,
        claude_login_json.as_ref(),
        people_overview_json.as_ref(),
        agy_probe.snapshot(),
        |conv_key, live_id, exited, updated_ms| {
            if exited && let Some(cached) = state.get_cached(conv_key, updated_ms) {
                return Some(cached.clone());
            }
            let params = match live_id {
                Some(id) if !id.is_empty() => json!({"id": id}),
                _ if !conv_key.is_empty() => json!({"conversation_key": conv_key}),
                _ => return None,
            };
            let value = client
                .call_timeout("agent_info", params, INFO_CALL_TIMEOUT)
                .ok()?;
            if exited && !conv_key.is_empty() {
                state.insert_cached(conv_key.to_owned(), updated_ms, value.clone());
            }
            Some(value)
        },
        now_ms,
        today_start,
    );

    // Local non-secret cache fallbacks (when no agent of that provider reported them).
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let local_claude = read_claude_local(home.as_deref(), claude_dir.as_deref(), now_ms);
    merge_local_claude(&mut snapshot.claude_accounts, local_claude);

    let state_dir = vendetta_protocol::state_directory();
    let omp_local = read_omp_limits(&state_dir.join("omp-limits.json"), now_ms);
    snapshot.omp_accounts = omp_local;

    snapshot
}

/// Pure assembly of [`UsageSnapshot`] from worker responses + `agy` state, testable without sockets.
#[allow(clippy::too_many_arguments)]
pub fn assemble(
    agents_json: &Value,
    history_json: &Value,
    teams_json: &Value,
    claude_login: Option<&Value>,
    people_overview: Option<&Value>,
    mut agy: AgyUsage,
    mut fetch_info: impl FnMut(&str, Option<&str>, bool, i64) -> Option<Value>,
    now_ms: i64,
    today_start_ms: i64,
) -> UsageSnapshot {
    let people_names = person_display_names(people_overview);
    let live_entries = agents_json["agents"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let history_entries = history_json["entries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();

    // Map conversation_key -> title for resolving team manager names.
    let mut titles_by_key: HashMap<String, String> = HashMap::new();
    for entry in live_entries.iter().chain(history_entries.iter()) {
        let key = entry["conversation_key"].as_str().unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let title = clean_agent_title(entry);
        if !title.is_empty() {
            titles_by_key.entry(key.to_owned()).or_insert(title);
        }
    }

    let managers_map = &teams_json["managers"];

    // Build candidate list: all live agents, plus ended conversations from today.
    let mut seen_keys = BTreeSet::new();
    let mut candidates: Vec<Candidate<'_>> = Vec::new();

    for entry in live_entries {
        let conv = entry["conversation_key"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if !conv.is_empty() {
            seen_keys.insert(conv.clone());
        }
        candidates.push(Candidate {
            entry,
            conv_key: conv,
            live_id: entry["id"].as_str().map(str::to_owned),
            live: true,
            today: true,
        });
    }

    // Also include non-live today conversations from history, newest first.
    let mut today_history: Vec<&Value> = history_entries
        .iter()
        .filter(|e| e["exited"] == true && e["updated_ms"].as_i64().unwrap_or(0) >= today_start_ms)
        .collect();
    today_history.sort_by_key(|e| std::cmp::Reverse(e["updated_ms"].as_i64().unwrap_or(0)));
    for entry in today_history {
        let conv = entry["conversation_key"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if !conv.is_empty() && !seen_keys.insert(conv.clone()) {
            continue;
        }
        candidates.push(Candidate {
            entry,
            conv_key: conv,
            live_id: None,
            live: false,
            today: true,
        });
    }

    // If no live/today codex or claude conversation ran, pick up to 1 recent from history
    // strictly for account limit discovery (not listed as a "today" consumer).
    for p in ["claude", "codex", "agy"] {
        let missing = !candidates
            .iter()
            .any(|c| c.entry["provider"].as_str() == Some(p));
        if missing
            && let Some(entry) = history_entries
                .iter()
                .filter(|e| e["provider"].as_str() == Some(p))
                .max_by_key(|e| e["updated_ms"].as_i64().unwrap_or(0))
        {
            let conv = entry["conversation_key"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if !conv.is_empty() && seen_keys.insert(conv.clone()) {
                candidates.push(Candidate {
                    entry,
                    conv_key: conv,
                    live_id: None,
                    live: false,
                    today: false,
                });
            }
        }
    }

    let started = Instant::now();
    let mut claude_readings: Vec<AccountReading> = Vec::new();
    let mut codex = CodexUsage::default();
    let mut agents: Vec<AgentConsumer> = Vec::new();
    let mut agy_fallback_limits: Vec<LimitWindow> = Vec::new();

    for cand in candidates.into_iter().take(MAX_AGENTS_INFO) {
        let updated_ms = cand.entry["updated_ms"].as_i64().unwrap_or(0);
        let info = if started.elapsed() < INFO_BUDGET {
            fetch_info(
                &cand.conv_key,
                cand.live_id.as_deref(),
                !cand.live,
                updated_ms,
            )
        } else {
            None
        };

        let provider = cand.entry["provider"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let person = cand.entry["person"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let login_source = info.as_ref().and_then(|v| {
            v["login"]["source"]
                .as_str()
                .or_else(|| {
                    v["logins"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .and_then(|l| l["source"].as_str())
                })
                .map(str::to_owned)
        });

        if let Some(info) = &info {
            let limits = parse_limits(&info["limits"], now_ms);
            let plan = info["plan"].as_str().and_then(|p| one_line(p, 64));
            let vendor = info["model"]["provider"].as_str().unwrap_or_default();

            if (provider == "claude" || (provider == "omp" && vendor == "anthropic"))
                && (!limits.is_empty() || plan.is_some())
            {
                let source = if person.is_some() {
                    AccountSource::Person
                } else if login_source.as_deref() == Some("coordinator") {
                    AccountSource::Coordinator
                } else {
                    AccountSource::Own
                };
                let owner_label = person
                    .as_deref()
                    .map(|p| people_names.get(p).map_or(p, String::as_str).to_owned());
                claude_readings.push(AccountReading {
                    source,
                    person_label: owner_label,
                    plan,
                    limits,
                });
            } else if provider == "codex" || (provider == "omp" && vendor == "openai-codex") {
                if codex.plan.is_none() {
                    codex.plan = plan;
                }
                if !codex.credits_unlimited && info["credits"].is_object() {
                    let credits = &info["credits"];
                    codex.credits_unlimited = credits["unlimited"] == true;
                    if codex.credits_balance.is_none() {
                        codex.credits_balance = credits["balance"]
                            .as_str()
                            .and_then(|b| one_line(b, 64))
                            .or_else(|| credits["balance"].as_f64().map(|n| n.to_string()));
                    }
                }
                merge_limits(&mut codex.limits, limits);
            } else if provider == "agy" && !limits.is_empty() {
                merge_limits(&mut agy_fallback_limits, limits);
            }
        }

        if !cand.today {
            continue;
        }

        let project = agent_project(cand.entry, &people_names);
        let team = resolve_team(&cand.conv_key, cand.entry, managers_map, &titles_by_key);
        let title = clean_agent_title(cand.entry);
        let state_str = if cand.live {
            cand.entry["state"].as_str().unwrap_or("unknown").to_owned()
        } else {
            "exited".to_owned()
        };

        let (supported, as_of_ms, model, model_vendor, context, session) = match &info {
            Some(info) => {
                let supported = info["supported"].as_bool().unwrap_or(true);
                let as_of = info["as_of_ms"].as_i64().filter(|t| *t > 0);
                let model = info["model"]["name"]
                    .as_str()
                    .or_else(|| info["model"]["id"].as_str())
                    .and_then(|s| one_line(s, 96));
                let model_vendor = info["model"]["provider_name"]
                    .as_str()
                    .and_then(|s| one_line(s, 48));
                let context = info["context"].is_object().then(|| ContextSummary {
                    used: info["context"]["used"].as_u64().unwrap_or(0),
                    window: info["context"]["window"].as_u64().filter(|w| *w > 0),
                });
                let session = info["session"].is_object().then(|| TokenTotals {
                    input: info["session"]["input"].as_u64().unwrap_or(0),
                    output: info["session"]["output"].as_u64().unwrap_or(0),
                    cache_read: info["session"]["cache_read"].as_u64().unwrap_or(0),
                    cache_write: info["session"]["cache_write"].as_u64().unwrap_or(0),
                    reasoning: info["session"]["reasoning"].as_u64(),
                    cost_usd: info["session"]["cost_usd"]
                        .as_f64()
                        .filter(|c| c.is_finite() && *c >= 0.0),
                    responses: info["session"]["responses"].as_u64().unwrap_or(0),
                });
                (supported, as_of, model, model_vendor, context, session)
            }
            None => (true, None, None, None, None, None),
        };

        agents.push(AgentConsumer {
            id: cand.entry["id"].as_str().unwrap_or_default().to_owned(),
            conversation_key: cand.conv_key,
            title: if title.is_empty() {
                format::provider_name(&provider)
            } else {
                title
            },
            provider,
            project,
            person: person.map(|p| people_names.get(&p).cloned().unwrap_or(p)),
            team,
            state: state_str,
            live: cand.live,
            updated_ms,
            as_of_ms,
            limit_resets_ms: cand.entry["limit_resets_ms"].as_i64().filter(|t| *t > 0),
            model,
            model_vendor,
            login_source,
            supported,
            context,
            session,
        });
    }

    // Sort agents: highest total tokens descending, then context used, then live, then updated_ms.
    agents.sort_by(|a, b| {
        b.total_tokens()
            .cmp(&a.total_tokens())
            .then_with(|| {
                b.context
                    .map_or(0, |c| c.used)
                    .cmp(&a.context.map_or(0, |c| c.used))
            })
            .then_with(|| b.live.cmp(&a.live))
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| a.title.cmp(&b.title))
    });

    if agy.tiers.is_empty() && !agy_fallback_limits.is_empty() {
        let as_of = agy_fallback_limits.iter().filter_map(|l| l.as_of_ms).max();
        let mut by_scope: BTreeMap<String, Vec<LimitWindow>> = BTreeMap::new();
        for lim in agy_fallback_limits {
            let tier = lim
                .scope
                .clone()
                .unwrap_or_else(|| "Antigravity".to_owned());
            by_scope.entry(tier).or_default().push(lim);
        }
        agy.state = SourceState::Ready;
        agy.as_of_ms = as_of;
        agy.tiers = by_scope
            .into_iter()
            .map(|(name, limits)| AgyTier {
                name,
                models: None,
                limits,
            })
            .collect();
    }

    let claude_accounts = group_claude_accounts(claude_readings);
    let proxy_sources = collect_proxy_sources(claude_login);
    let shares = collect_shares(claude_login, people_overview, &people_names);

    UsageSnapshot {
        as_of_ms: now_ms,
        claude_accounts,
        proxy_sources,
        agy,
        codex,
        omp_accounts: Vec::new(),
        shares,
        agents,
    }
}

struct Candidate<'a> {
    entry: &'a Value,
    conv_key: String,
    live_id: Option<String>,
    live: bool,
    today: bool,
}

#[derive(Clone)]
struct AccountReading {
    source: AccountSource,
    person_label: Option<String>,
    plan: Option<String>,
    limits: Vec<LimitWindow>,
}

fn same_account(a: &AccountReading, b: &AccountReading) -> bool {
    const SLACK_MS: i64 = 60_000;
    const CADENCE_MINUTES: u64 = 24 * 60;
    if a.source != b.source || a.person_label != b.person_label {
        return false;
    }
    let windows = |r: &AccountReading| -> Vec<(u64, i64)> {
        r.limits
            .iter()
            .filter(|l| l.scope.is_none())
            .filter_map(|l| Some((l.window_minutes?, l.resets_at_ms?)))
            .collect()
    };
    let bw = windows(b);
    let longest = windows(a)
        .into_iter()
        .filter_map(|(mins, ra)| {
            let (_, rb) = bw.iter().find(|(mb, _)| *mb == mins)?;
            Some((mins, ra, *rb))
        })
        .max_by_key(|&(mins, _, _)| mins);
    let Some((mins, ra, rb)) = longest else {
        // If both have no reset timestamps (e.g. just plan), group under same source+person.
        return a.limits.is_empty() && b.limits.is_empty();
    };
    let apart = (ra - rb).abs();
    let off = if mins >= CADENCE_MINUTES {
        let window = (mins as i64) * 60_000;
        (apart % window).min(window - apart % window)
    } else {
        apart
    };
    off <= SLACK_MS
}

fn group_claude_accounts(readings: Vec<AccountReading>) -> Vec<ClaudeAccount> {
    let mut groups: Vec<Vec<AccountReading>> = Vec::new();
    for reading in readings {
        if let Some(group) = groups
            .iter_mut()
            .find(|g| g.iter().any(|existing| same_account(existing, &reading)))
        {
            group.push(reading);
        } else {
            groups.push(vec![reading]);
        }
    }
    let mut accounts: Vec<ClaudeAccount> = Vec::new();
    let mut counts: HashMap<(u8, String), usize> = HashMap::new();
    for group in groups {
        let first = &group[0];
        let source = first.source;
        let base_label = match source {
            AccountSource::Own => "Owner".to_owned(),
            AccountSource::Coordinator => "Coordinator".to_owned(),
            AccountSource::Person => first
                .person_label
                .clone()
                .unwrap_or_else(|| "Person".to_owned()),
        };
        let mut plan: Option<String> = None;
        let mut limits = Vec::new();
        for reading in group {
            if plan.is_none() {
                plan = reading.plan;
            }
            merge_limits(&mut limits, reading.limits);
        }
        let kind_ord = match source {
            AccountSource::Own => 0,
            AccountSource::Coordinator => 1,
            AccountSource::Person => 2,
        };
        let n = counts.entry((kind_ord, base_label.clone())).or_insert(0);
        *n += 1;
        let label = if *n == 1 {
            base_label.clone()
        } else {
            format!("{base_label} {}", *n)
        };
        let id = format!(
            "{}:{}:{}",
            match source {
                AccountSource::Own => "own",
                AccountSource::Coordinator => "coordinator",
                AccountSource::Person => "person",
            },
            base_label.to_lowercase().replace(' ', "-"),
            *n
        );
        accounts.push(ClaudeAccount {
            id,
            label,
            source,
            plan,
            limits,
        });
    }
    accounts.sort_by_key(|a| match a.source {
        AccountSource::Own => 0,
        AccountSource::Coordinator => 1,
        AccountSource::Person => 2,
    });
    accounts
}

/// Merge local `.claude.json` limits into existing `claude_accounts` (under `Own`)
/// without creating duplicates if live agents already read the same account.
fn merge_local_claude(accounts: &mut Vec<ClaudeAccount>, local: Vec<ClaudeAccount>) {
    for loc in local {
        if let Some(existing) = accounts.iter_mut().find(|acc| {
            acc.source == AccountSource::Own
                && (acc.limits.is_empty()
                    || loc.limits.is_empty()
                    || same_account(
                        &AccountReading {
                            source: acc.source,
                            person_label: None,
                            plan: acc.plan.clone(),
                            limits: acc.limits.clone(),
                        },
                        &AccountReading {
                            source: loc.source,
                            person_label: None,
                            plan: loc.plan.clone(),
                            limits: loc.limits.clone(),
                        },
                    ))
        }) {
            if existing.plan.is_none() {
                existing.plan = loc.plan;
            }
            merge_limits(&mut existing.limits, loc.limits);
        } else {
            accounts.push(loc);
        }
    }
}

fn clean_agent_title(entry: &Value) -> String {
    if entry["master"] == true {
        return "Master".into();
    }
    let raw = entry["title"].as_str().unwrap_or_default();
    let clean = vendetta_app_wire::clean_title(raw, None);
    if !clean.is_empty() {
        return clean;
    }
    entry["tab"]
        .as_str()
        .and_then(|t| one_line(t, 96))
        .unwrap_or_default()
}

fn agent_project(entry: &Value, people_names: &HashMap<String, String>) -> String {
    let raw = entry["project_name"]
        .as_str()
        .filter(|p| !p.is_empty())
        .or_else(|| entry["project"].as_str().filter(|p| !p.is_empty()))
        .or_else(|| entry["tmux_session"].as_str().filter(|p| !p.is_empty()))
        .unwrap_or("No project");
    let clean = one_line(raw, 80).unwrap_or_else(|| "No project".into());
    if let Some(person) = entry["person"].as_str().filter(|p| !p.is_empty()) {
        let display = people_names.get(person).map_or(person, String::as_str);
        if !clean.starts_with(display) {
            return format!("{display} · {clean}");
        }
    }
    clean
}

fn resolve_team(
    conv_key: &str,
    entry: &Value,
    managers_map: &Value,
    titles_by_key: &HashMap<String, String>,
) -> Option<String> {
    let manager_keys: Vec<&str> = managers_map
        .get(conv_key)
        .and_then(Value::as_array)
        .or_else(|| entry["managers"].as_array())
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let root_key = manager_keys.first()?;
    titles_by_key
        .get(*root_key)
        .cloned()
        .or_else(|| Some("Team".into()))
}

fn person_display_names(people_overview: Option<&Value>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(overview) = people_overview else {
        return map;
    };
    for person in overview["people"].as_array().into_iter().flatten() {
        let Some(name) = person["name"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let display = person["display_name"]
            .as_str()
            .and_then(|s| one_line(s, 64))
            .unwrap_or_else(|| name.to_owned());
        map.insert(name.to_owned(), display);
    }
    map
}

fn collect_proxy_sources(claude_login: Option<&Value>) -> Vec<ProxySourceStatus> {
    let Some(status) = claude_login else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let sources = &status["sources"];
    if sources["own"].is_object() {
        push_proxy_side(&mut out, "own", "This worker", &sources["own"]);
    }
    match status["coordinator"].as_str() {
        Some("serving") if sources["coordinator"].is_object() => {
            push_proxy_side(
                &mut out,
                "coordinator",
                "Coordinator",
                &sources["coordinator"],
            );
        }
        Some("unreachable") => {
            out.push(ProxySourceStatus {
                id: "coordinator:claude".into(),
                label: "Coordinator".into(),
                provider: "claude".into(),
                present: false,
                error: Some("Unreachable".into()),
                ..ProxySourceStatus::default()
            });
        }
        _ => {}
    }
    out
}

fn push_proxy_side(out: &mut Vec<ProxySourceStatus>, side: &str, label: &str, source: &Value) {
    out.push(ProxySourceStatus {
        id: format!("{side}:claude"),
        label: label.to_owned(),
        provider: "claude".into(),
        present: source["present"] == true,
        plan: None,
        expires_ms: source["expires_ms"].as_u64(),
        refreshed_ms: source["refreshed_ms"].as_u64(),
        refresh: source["refresh"].as_str().and_then(|s| one_line(s, 32)),
        synced: source["synced"].as_str().and_then(|s| one_line(s, 32)),
        error: None,
    });
    for (key, provider) in [("codex", "codex"), ("agy", "agy")] {
        if source[key].is_object() {
            let sub = &source[key];
            out.push(ProxySourceStatus {
                id: format!("{side}:{provider}"),
                label: label.to_owned(),
                provider: provider.into(),
                present: sub["present"] == true,
                plan: sub["plan"].as_str().and_then(|s| one_line(s, 48)),
                expires_ms: sub["expires_ms"].as_u64(),
                refreshed_ms: sub["refreshed_ms"].as_u64(),
                refresh: sub["refresh"].as_str().and_then(|s| one_line(s, 32)),
                synced: None,
                error: None,
            });
        }
    }
}

fn collect_shares(
    claude_login: Option<&Value>,
    people_overview: Option<&Value>,
    names: &HashMap<String, String>,
) -> Vec<LoginShare> {
    let mut shares = Vec::new();
    let mut seen_people = BTreeSet::new();
    if let Some(status) = claude_login {
        for target in status["targets"].as_array().into_iter().flatten() {
            let id = target["id"].as_str().unwrap_or_default().to_owned();
            if id.is_empty() {
                continue;
            }
            let instance = target["instance"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let person = instance
                .as_deref()
                .map(|p| names.get(p).cloned().unwrap_or_else(|| p.to_owned()));
            if let Some(inst) = &instance {
                seen_people.insert(inst.clone());
            }
            let sandbox = target["sandbox"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let label = if id == "host" {
                "Your agents here".to_owned()
            } else {
                match (&person, &sandbox) {
                    (Some(p), Some(s)) => format!("{p} · {s}"),
                    (Some(p), None) => p.clone(),
                    (None, Some(s)) => s.clone(),
                    (None, None) => id.clone(),
                }
            };
            shares.push(LoginShare {
                id,
                label,
                person,
                sandbox,
                login_source: target["login"].as_str().unwrap_or("own").to_owned(),
                state: target["state"].as_str().unwrap_or("ready").to_owned(),
                requests: target["requests"].as_u64().unwrap_or(0),
                input_tokens: target["input_tokens"].as_u64().unwrap_or(0),
                output_tokens: target["output_tokens"].as_u64().unwrap_or(0),
                last_used_ms: target["last_used_ms"].as_i64().filter(|t| *t > 0),
                error: target["error"].as_str().and_then(|s| one_line(s, 120)),
            });
        }
    }
    if let Some(overview) = people_overview {
        for person in overview["people"].as_array().into_iter().flatten() {
            let Some(name) = person["name"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            if seen_people.contains(name) {
                continue;
            }
            let gets_claude = person["sharing"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| item["what"] == "claude");
            if !gets_claude {
                continue;
            }
            let display = names.get(name).cloned().unwrap_or_else(|| name.to_owned());
            let login_source = person["sharing"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["what"] == "claude")
                .and_then(|item| item["login"]["uses"].as_str())
                .unwrap_or("own")
                .to_owned();
            shares.push(LoginShare {
                id: format!("person:{name}"),
                label: display.clone(),
                person: Some(display),
                sandbox: None,
                login_source,
                state: "granted".into(),
                requests: 0,
                input_tokens: 0,
                output_tokens: 0,
                last_used_ms: None,
                error: None,
            });
        }
    }
    shares.sort_by(|a, b| {
        b.total_tokens()
            .cmp(&a.total_tokens())
            .then_with(|| b.requests.cmp(&a.requests))
            .then_with(|| a.label.cmp(&b.label))
    });
    shares
}

fn parse_limits(value: &Value, now_ms: i64) -> Vec<LimitWindow> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|l| {
            let name = l["name"].as_str().and_then(|s| one_line(s, 64))?;
            let used = l["used_percent"].as_f64().filter(|u| u.is_finite())?;
            let resets_at_ms = l["resets_at_ms"].as_i64().filter(|t| *t > 0);
            if resets_at_ms.is_some_and(|r| r <= now_ms) {
                return None;
            }
            Some(LimitWindow {
                name,
                scope: l["scope"].as_str().and_then(|s| one_line(s, 64)),
                used_percent: used,
                window_minutes: l["window_minutes"].as_u64().filter(|m| *m > 0),
                resets_at_ms,
                as_of_ms: l["as_of_ms"].as_i64().filter(|t| *t > 0),
            })
        })
        .collect()
}

/// Same merge semantics as `plugins/harness-claude/src/usage.rs::merge_limits`.
pub fn merge_limits(limits: &mut Vec<LimitWindow>, readings: Vec<LimitWindow>) {
    const SAME: i64 = 60_000;
    const SLACK: f64 = 2.0;
    for reading in readings {
        let Some(known) = limits
            .iter_mut()
            .find(|l| l.name == reading.name && l.scope == reading.scope)
        else {
            limits.push(reading);
            continue;
        };
        match (known.resets_at_ms, reading.resets_at_ms) {
            (Some(a), Some(b)) if b > a + SAME => *known = reading,
            (Some(a), Some(b)) if a > b + SAME => {}
            _ => {
                let (older, newer) = match (known.as_of_ms, reading.as_of_ms) {
                    (Some(a), Some(b)) if b >= a => (known.used_percent, reading.used_percent),
                    (Some(_), Some(_)) => (reading.used_percent, known.used_percent),
                    (Some(_), None) => (f64::NEG_INFINITY, known.used_percent),
                    (None, Some(_)) => (f64::NEG_INFINITY, reading.used_percent),
                    (None, None) => (
                        f64::NEG_INFINITY,
                        known.used_percent.max(reading.used_percent),
                    ),
                };
                known.used_percent = if older - newer > SLACK {
                    newer
                } else {
                    older.max(newer)
                };
                known.as_of_ms = known.as_of_ms.max(reading.as_of_ms);
                known.resets_at_ms = known.resets_at_ms.or(reading.resets_at_ms);
            }
        }
    }
}

/// Reads non-secret `.claude.json` usage cache from standard config locations.
/// Never reads `.credentials.json` or `emailAddress`.
pub fn read_claude_local(
    home: Option<&Path>,
    config_dir: Option<&Path>,
    now_ms: i64,
) -> Vec<ClaudeAccount> {
    let mut candidates = Vec::new();
    if let Some(dir) = config_dir {
        candidates.push(dir.join(".claude.json"));
    }
    if let Some(home) = home {
        candidates.push(home.join(".claude/.claude.json"));
        candidates.push(home.join(".claude.json"));
    }
    let mut seen_paths = BTreeSet::new();
    let mut out = Vec::new();
    for path in candidates {
        let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_paths.insert(canon) {
            continue;
        }
        let Some(value) = read_json_bounded(&path, MAX_CLAUDE_JSON_BYTES) else {
            continue;
        };
        if let Some(acc) = parse_claude_json(&value, now_ms) {
            out.push(acc);
        }
    }
    out
}

pub fn parse_claude_json(value: &Value, now_ms: i64) -> Option<ClaudeAccount> {
    let account = &value["oauthAccount"];
    let uuid = account["accountUuid"].as_str().filter(|s| !s.is_empty())?;
    let plan = account["organizationType"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|kind| {
            claude_plan_name(
                kind,
                account["organizationRateLimitTier"]
                    .as_str()
                    .unwrap_or_default(),
            )
        });
    let cached = &value["cachedUsageUtilization"];
    let mut limits = Vec::new();
    if cached["accountUuid"] == uuid {
        let as_of = cached["fetchedAtMs"].as_i64().filter(|t| *t > 0);
        for (key, name, minutes, scope) in [
            ("five_hour", "5-hour", 300_u64, None),
            ("seven_day", "weekly", 10080_u64, None),
            ("seven_day_opus", "weekly", 10080_u64, Some("Opus")),
            ("seven_day_sonnet", "weekly", 10080_u64, Some("Sonnet")),
        ] {
            let window = &cached["utilization"][key];
            let Some(used) = window["utilization"].as_f64().filter(|u| u.is_finite()) else {
                continue;
            };
            let resets_at_ms = window["resets_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp_millis());
            if resets_at_ms.is_some_and(|r| r <= now_ms) {
                continue;
            }
            limits.push(LimitWindow {
                name: name.to_owned(),
                scope: scope.map(str::to_owned),
                used_percent: used,
                window_minutes: Some(minutes),
                resets_at_ms,
                as_of_ms: as_of,
            });
        }
    }
    if plan.is_none() && limits.is_empty() {
        return None;
    }
    Some(ClaudeAccount {
        id: "own:owner:1".into(),
        label: "Owner".into(),
        source: AccountSource::Own,
        plan,
        limits,
    })
}

fn claude_plan_name(kind: &str, tier: &str) -> String {
    let kind = kind.strip_prefix("claude_").unwrap_or(kind);
    let multiple = tier.rsplit('_').next().filter(|multiple| {
        multiple.len() >= 2
            && multiple.ends_with('x')
            && multiple[..multiple.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_digit())
    });
    match multiple {
        Some(multiple) if tier.contains(kind) => format!("{kind} {multiple}"),
        _ => kind.to_owned(),
    }
}

/// Reads `$XDG_STATE_HOME/vendetta/omp-limits.json`.
pub fn read_omp_limits(path: &Path, now_ms: i64) -> Vec<OmpAccount> {
    let Some(value) = read_json_bounded(path, 256 * 1024) else {
        return Vec::new();
    };
    let Some(obj) = value.as_object() else {
        return Vec::new();
    };
    let mut accounts = Vec::new();
    for (provider, account) in obj.iter().take(16) {
        let plan = account["plan"].as_str().and_then(|s| one_line(s, 64));
        let as_of_ms = account["as_of_ms"].as_i64().filter(|t| *t > 0);
        let limits: Vec<LimitWindow> = account["limits"]
            .as_array()
            .into_iter()
            .flatten()
            .take(16)
            .filter_map(|limit| {
                let used = limit["used_percent"]
                    .as_f64()
                    .filter(|u| u.is_finite() && (0.0..=1000.0).contains(u))?;
                let resets = limit["resets_at_ms"].as_i64().filter(|t| *t > 0);
                if resets.is_some_and(|r| r <= now_ms) {
                    return None;
                }
                let minutes = limit["window_minutes"].as_u64().filter(|m| *m > 0);
                let name = match minutes {
                    Some(m) => window_name(m),
                    None => limit["name"].as_str().and_then(|s| one_line(s, 64))?,
                };
                Some(LimitWindow {
                    name,
                    scope: limit["scope"].as_str().and_then(|s| one_line(s, 64)),
                    used_percent: used,
                    window_minutes: minutes,
                    resets_at_ms: resets,
                    as_of_ms,
                })
            })
            .collect();
        if limits.is_empty() && plan.is_none() {
            continue;
        }
        accounts.push(OmpAccount {
            provider: provider.clone(),
            label: format::provider_name(provider),
            plan,
            as_of_ms,
            limits,
        });
    }
    accounts
}

fn window_name(minutes: u64) -> String {
    match minutes {
        300 => "5-hour".into(),
        1440 => "daily".into(),
        10080 => "weekly".into(),
        40320..=44640 => "monthly".into(),
        _ if minutes.is_multiple_of(1440) => format!("{}-day", minutes / 1440),
        _ if minutes.is_multiple_of(60) => format!("{}-hour", minutes / 60),
        _ => format!("{minutes}-minute"),
    }
}

/// Parses `agy usage --json` output into per-tier quotas.
pub fn parse_agy_usage(text: &str, as_of_ms: i64, now_ms: i64) -> Option<AgyUsage> {
    let value: Value = serde_json::from_str(text).ok()?;
    let groups = value["command"]["data"]["groups"].as_array()?;
    let mut tiers = Vec::new();
    for group in groups.iter().take(8) {
        let Some(name) = group["name"].as_str().and_then(|s| one_line(s, 64)) else {
            continue;
        };
        let models = group["description"].as_str().and_then(|desc| {
            let clean = desc
                .strip_prefix("Models within this group:")
                .unwrap_or(desc);
            one_line(clean, 160)
        });
        let limits: Vec<LimitWindow> = group["buckets"]
            .as_array()
            .into_iter()
            .flatten()
            .take(8)
            .filter_map(|bucket| {
                let remaining = bucket["remaining_fraction"].as_f64()?;
                if !(0.0..=1.0).contains(&remaining) {
                    return None;
                }
                let resets_at_ms = bucket["reset_time"]
                    .as_str()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.timestamp_millis());
                if resets_at_ms.is_some_and(|r| r <= now_ms) {
                    return None;
                }
                let window_minutes = match bucket["window"].as_str() {
                    Some("weekly") => Some(7 * 24 * 60),
                    Some("daily") => Some(24 * 60),
                    Some("5h") => Some(300),
                    _ => None,
                };
                let win_name = match bucket["window"].as_str() {
                    Some("weekly") => "Weekly".to_owned(),
                    Some("daily") => "Daily".to_owned(),
                    Some("5h") => "5-hour".to_owned(),
                    _ => bucket["name"].as_str().and_then(|s| one_line(s, 64))?,
                };
                Some(LimitWindow {
                    name: win_name,
                    scope: Some(name.clone()),
                    used_percent: ((1.0 - remaining) * 1000.0).round() / 10.0,
                    window_minutes,
                    resets_at_ms,
                    as_of_ms: Some(as_of_ms),
                })
            })
            .collect();
        if !limits.is_empty() {
            tiers.push(AgyTier {
                name,
                models,
                limits,
            });
        }
    }
    Some(AgyUsage {
        state: if tiers.is_empty() {
            SourceState::Unavailable
        } else {
            SourceState::Ready
        },
        as_of_ms: Some(as_of_ms),
        note: tiers.is_empty().then(|| "No active quota buckets".into()),
        tiers,
    })
}

/// Bridge env when `agy` is configured to use the coordinator's login bridge.
/// Only compares against the bridge placeholder key; never stores or logs any token.
fn bridge_environment(home: &Path, state: &Path) -> Vec<(String, String)> {
    let stored = std::fs::read(home.join(".gemini/antigravity-cli/antigravity-oauth-token"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let placeholder = stored
        .as_ref()
        .and_then(|s| s["token"]["access_token"].as_str());
    let bridge = std::fs::read(state.join("coordinator/login-bridge.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let (Some(placeholder), Some(bridge)) = (placeholder, bridge) else {
        return Vec::new();
    };
    let (Some(port), Some(key)) = (bridge["port"].as_u64(), bridge["agy_key"].as_str()) else {
        return Vec::new();
    };
    if placeholder != key {
        return Vec::new();
    }
    let origin = format!("http://127.0.0.1:{port}");
    vec![
        ("CLOUD_CODE_URL".into(), origin.clone()),
        (
            "USER_INFO_OVERRIDE_URL".into(),
            format!("{origin}/userinfo"),
        ),
        ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into()),
    ]
}

fn find_agy(home: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if let Some(path) = std::env::var_os("PATH") {
        for folder in std::env::split_paths(&path) {
            let cand = folder.join("agy");
            if is_exec(&cand) {
                return Some(cand);
            }
        }
    }
    let fallback = home.join(".local/bin/agy");
    is_exec(&fallback).then_some(fallback)
}

fn run_agy_usage(now_ms: i64) -> Result<AgyUsage, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let Some(bin) = find_agy(&home) else {
        return Err("agy CLI not installed".into());
    };
    let mut command = Command::new(bin);
    command
        .args(["usage", "--json"])
        .envs(bridge_environment(
            &home,
            &vendetta_protocol::state_directory(),
        ))
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1")
        .current_dir(std::env::temp_dir());
    let mut child = vendetta_instance::own_unit(command, "agy-usage-probe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not start agy".to_owned())?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("agy produced no output".into());
    };
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        stdout.take(AGY_MAX_OUTPUT).read_to_string(&mut text).ok()?;
        Some(text)
    });
    let deadline = Instant::now() + AGY_RUN_LIMIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let text = reader
        .join()
        .ok()
        .flatten()
        .ok_or_else(|| "agy timed out".to_owned())?;
    if !status.is_some_and(|s| s.success()) {
        return Err("agy usage unavailable (sign in with agy)".into());
    }
    parse_agy_usage(&text, now_ms, now_ms).ok_or_else(|| "Could not parse agy usage".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_usage_json_with_tiers_and_5h_weekly_buckets() {
        let raw = r#"{
          "command": {
            "name": "usage",
            "data": {
              "groups": [
                {
                  "name": "Gemini Models",
                  "description": "Models within this group: Gemini 4 Neon, Gemini 4 Hydrogen",
                  "buckets": [
                    {"id": "gemini-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 0.75, "reset_time": "2026-12-21T14:10:20Z"},
                    {"id": "gemini-5h", "name": "Five Hour Limit Remaining", "window": "5h", "remaining_fraction": 0.4, "reset_time": "2026-12-14T19:10:20Z"}
                  ]
                },
                {
                  "name": "Claude and GPT models",
                  "description": "Models within this group: Claude Opus 5.5, Claude Sonnet 5.5",
                  "buckets": [
                    {"id": "3p-weekly", "name": "Weekly Limit Remaining", "window": "weekly", "remaining_fraction": 1}
                  ]
                }
              ]
            }
          }
        }"#;
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-14T16:00:00Z")
            .unwrap()
            .timestamp_millis();
        let parsed = parse_agy_usage(raw, now, now).unwrap();
        assert_eq!(parsed.state, SourceState::Ready);
        assert_eq!(parsed.tiers.len(), 2);
        assert_eq!(parsed.tiers[0].name, "Gemini Models");
        assert_eq!(
            parsed.tiers[0].models.as_deref(),
            Some("Gemini 4 Neon, Gemini 4 Hydrogen")
        );
        assert_eq!(parsed.tiers[0].limits.len(), 2);
        assert_eq!(parsed.tiers[0].limits[0].name, "Weekly");
        assert_eq!(parsed.tiers[0].limits[0].used_percent, 25.0);
        assert_eq!(parsed.tiers[0].limits[1].name, "5-hour");
        assert_eq!(parsed.tiers[0].limits[1].used_percent, 60.0);
        assert_eq!(parsed.tiers[1].name, "Claude and GPT models");
        assert_eq!(parsed.tiers[1].limits[0].used_percent, 0.0);
    }

    #[test]
    fn reads_claude_json_without_exposing_email_or_tokens() {
        let now = 1_800_000_000_000_i64;
        let later = chrono::DateTime::from_timestamp_millis(now + 3_600_000)
            .unwrap()
            .to_rfc3339();
        let raw = json!({
            "oauthAccount": {
                "accountUuid": "acc-1",
                "emailAddress": "secret@example.com",
                "organizationType": "claude_max",
                "organizationRateLimitTier": "default_claude_max_20x"
            },
            "cachedUsageUtilization": {
                "accountUuid": "acc-1",
                "fetchedAtMs": now - 120_000,
                "utilization": {
                    "five_hour": {"utilization": 42.0, "resets_at": later},
                    "seven_day": {"utilization": 68.0, "resets_at": later}
                }
            }
        });
        let acc = parse_claude_json(&raw, now).unwrap();
        assert_eq!(acc.plan.as_deref(), Some("max 20x"));
        assert_eq!(acc.limits.len(), 2);
        assert_eq!(acc.limits[0].used_percent, 42.0);
        assert_eq!(acc.limits[1].used_percent, 68.0);
        assert!(
            !serde_json::to_string(&acc)
                .unwrap()
                .contains("secret@example.com")
        );
        assert!(!serde_json::to_string(&acc).unwrap().contains("acc-1"));
    }

    #[test]
    fn reads_omp_limits_json_leaving_out_expired_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("omp-limits.json");
        let now = 10_000_i64;
        std::fs::write(
            &path,
            json!({
                "anthropic": {
                    "plan": "max",
                    "as_of_ms": 9_000,
                    "limits": [
                        {"name": "5-hour", "window_minutes": 300, "used_percent": 35.0, "resets_at_ms": 50_000},
                        {"name": "Old", "used_percent": 90.0, "resets_at_ms": 5_000}
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();
        let accounts = read_omp_limits(&path, now);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].label, "Claude");
        assert_eq!(accounts[0].limits.len(), 1);
        assert_eq!(accounts[0].limits[0].used_percent, 35.0);
    }

    #[test]
    fn groups_claude_accounts_by_source_and_reset_time_and_builds_shares() {
        let now = 1_800_000_000_000_i64;
        let reset_own = now + 7_200_000;
        let reset_coord = now + 10_800_000;
        let agents = json!({
            "agents": [
                {
                    "id": "a1", "provider": "claude", "title": "usage-plugin",
                    "project_name": "vendetta", "state": "running", "updated_ms": now - 10_000,
                    "conversation_key": "c:a1", "managers": ["c:master"]
                },
                {
                    "id": "a2", "provider": "codex", "title": "Fix HUD",
                    "project_name": "vendetta", "state": "idle", "updated_ms": now - 20_000,
                    "conversation_key": "c:a2", "person": "ana"
                }
            ]
        });
        let history = json!({
            "entries": [
                {
                    "provider": "claude", "title": "Master", "project": "Chats",
                    "exited": false, "master": true, "updated_ms": now - 5_000,
                    "conversation_key": "c:master"
                },
                {
                    "provider": "omp", "title": "Billing fix", "project": "billing",
                    "exited": true, "updated_ms": now - 60_000,
                    "conversation_key": "c:old"
                }
            ]
        });
        let teams = json!({"managers": {"c:a1": ["c:master"]}});
        let claude_login = json!({
            "plugin": "running",
            "coordinator": "serving",
            "sources": {
                "own": {"present": true, "expires_ms": now + 3_600_000, "refresh": "ok"},
                "coordinator": {"present": true, "expires_ms": now + 3_600_000, "codex": {"present": true, "plan": "pro"}}
            },
            "targets": [
                {"id": "instance:ana/sandbox:garden", "instance": "ana", "sandbox": "garden",
                 "login": "coordinator", "state": "active", "requests": 14,
                 "input_tokens": 120_000, "output_tokens": 8_000, "last_used_ms": now - 30_000}
            ]
        });
        let people = json!({
            "people": [
                {"name": "ana", "display_name": "Ana", "sharing": [{"what": "claude"}]},
                {"name": "milo", "display_name": "Milo", "sharing": [{"what": "claude", "login": {"uses": "own"}}]}
            ]
        });
        let snapshot = assemble(
            &agents,
            &history,
            &teams,
            Some(&claude_login),
            Some(&people),
            AgyUsage::default(),
            |key, _, _, _| match key {
                "c:a1" => Some(json!({
                    "provider": "claude", "supported": true, "as_of_ms": now - 5_000,
                    "plan": "max 20x",
                    "model": {"id": "claude-opus-5-5", "name": "Opus 5.5"},
                    "context": {"used": 240_000, "window": 1_000_000},
                    "session": {"input": 40_000, "output": 12_000, "cache_read": 500_000, "cache_write": 20_000, "cost_usd": 1.85, "responses": 18},
                    "limits": [
                        {"name": "5-hour", "used_percent": 32.0, "window_minutes": 300, "resets_at_ms": reset_own, "as_of_ms": now - 5_000},
                        {"name": "weekly", "used_percent": 55.0, "window_minutes": 10080, "resets_at_ms": reset_own + 86_400_000, "as_of_ms": now - 5_000}
                    ],
                    "login": {"provider": "claude", "source": "own"}
                })),
                "c:a2" => Some(json!({
                    "provider": "codex", "supported": true, "as_of_ms": now - 20_000,
                    "plan": "pro", "credits": {"unlimited": true},
                    "model": {"id": "gpt-5-5-codex", "name": "GPT-5.5 Codex"},
                    "context": {"used": 80_000, "window": 200_000},
                    "session": {"input": 50_000, "output": 5_000, "cache_read": 10_000, "cache_write": 0, "responses": 6},
                    "limits": [
                        {"name": "5-hour", "used_percent": 18.0, "window_minutes": 300, "resets_at_ms": reset_coord, "as_of_ms": now - 20_000}
                    ]
                })),
                "c:old" => Some(json!({
                    "provider": "omp", "supported": true, "as_of_ms": now - 60_000,
                    "model": {"id": "claude-sonnet-5-5", "name": "Sonnet 5.5", "provider": "anthropic", "provider_name": "Claude"},
                    "session": {"input": 20_000, "output": 3_000, "cache_read": 80_000, "cache_write": 0, "cost_usd": 0.42, "responses": 4},
                    "limits": []
                })),
                _ => None,
            },
            now,
            now - 3_600_000,
        );
        assert_eq!(snapshot.claude_accounts.len(), 1);
        assert_eq!(snapshot.claude_accounts[0].label, "Owner");
        assert_eq!(snapshot.codex.plan.as_deref(), Some("pro"));
        assert!(snapshot.codex.credits_unlimited);
        assert_eq!(snapshot.shares.len(), 2);
        assert_eq!(snapshot.shares[0].label, "Ana · garden");
        assert_eq!(snapshot.shares[1].label, "Milo");
        assert_eq!(snapshot.shares[1].state, "granted");
        assert_eq!(snapshot.agents.len(), 3);
        assert_eq!(snapshot.agents[0].team.as_deref(), Some("Master"));
        assert_eq!(snapshot.agents[1].project, "billing");
        assert_eq!(snapshot.agents[2].project, "Ana · vendetta");
    }
}
