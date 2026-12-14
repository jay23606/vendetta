//! Data collection for the Usage plugin: reads worker state (`harnesses`,
//! `harness_call`, `list_agents`, `agent_info` for distinct login probes, and
//! `people_overview` only when a login belongs to a person) alongside local
//! non-secret caches (`.claude.json`, `omp-limits.json`). Never reads, stores,
//! or prints tokens, credentials, email addresses, or prompts.

use crate::format;
use crate::model::{
    AccountSource, AgyTier, AgyUsage, ClaudeAccount, CodexUsage, LimitWindow, OmpAccount,
    SourceState, UsageSnapshot,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use vendetta_protocol::Client;

const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const INFO_CALL_TIMEOUT: Duration = Duration::from_secs(4);
const INFO_BUDGET: Duration = Duration::from_secs(12);
const MAX_LOGIN_PROBES: usize = 12;
const MAX_CLAUDE_JSON_BYTES: u64 = 16 * 1024 * 1024;

/// Which worker data sources to re-read on a wake or backstop tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollectScope {
    pub agents: bool,
    pub people: bool,
    pub harnesses: bool,
    pub agy_quota: bool,
}

impl CollectScope {
    pub const fn all() -> Self {
        Self {
            agents: true,
            people: true,
            harnesses: true,
            agy_quota: true,
        }
    }

    pub fn any(self) -> bool {
        self.agents || self.people || self.harnesses || self.agy_quota
    }

    pub fn merge(&mut self, other: Self) {
        self.agents |= other.agents;
        self.people |= other.people;
        self.harnesses |= other.harnesses;
        self.agy_quota |= other.agy_quota;
    }
}

/// Cached worker responses across wakes so each source refreshes only on its
/// own events or the backstop timer.
#[derive(Default)]
pub struct CollectorState {
    live_info: HashMap<String, Value>,
    agents_json: Value,
    people_overview: Option<Value>,
    pub agy_running: bool,
    pub agy_limits: Vec<LimitWindow>,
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

fn agy_from_limits(limits: Vec<LimitWindow>) -> AgyUsage {
    if limits.is_empty() {
        return AgyUsage::default();
    }
    let as_of = limits.iter().filter_map(|l| l.as_of_ms).max();
    let mut by_scope: BTreeMap<String, Vec<LimitWindow>> = BTreeMap::new();
    for lim in limits {
        let tier = lim
            .scope
            .clone()
            .unwrap_or_else(|| "Antigravity".to_owned());
        by_scope.entry(tier).or_default().push(lim);
    }
    AgyUsage {
        state: SourceState::Ready,
        as_of_ms: as_of,
        note: None,
        tiers: by_scope
            .into_iter()
            .map(|(name, limits)| AgyTier {
                name,
                models: None,
                limits,
            })
            .collect(),
    }
}

fn info_cache_key<'a>(conv_key: &'a str, live_id: Option<&'a str>) -> &'a str {
    if !conv_key.is_empty() {
        conv_key
    } else {
        live_id.unwrap_or_default()
    }
}

fn has_person_agent(agents_json: &Value) -> bool {
    agents_json["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|entry| {
            entry["person"].as_str().is_some_and(|s| !s.is_empty())
                && matches!(
                    entry["provider"].as_str(),
                    Some("claude" | "codex" | "omp" | "agy")
                )
        })
}

/// Collects a snapshot using the worker control client, reading each source
/// only when its scope flag is set, and reusing cached data otherwise.
pub fn collect(
    client: &Client,
    state: &mut CollectorState,
    scope: CollectScope,
    now_ms: i64,
) -> UsageSnapshot {
    if scope.harnesses
        && let Ok(listed) = client.call_timeout("harnesses", json!({}), CALL_TIMEOUT)
    {
        state.agy_running = listed["harnesses"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|h| h["id"] == "agy" && h["running"] == true);
        if !state.agy_running {
            state.agy_limits.clear();
        }
    }
    if scope.agents
        && let Ok(v) = client.call_timeout("list_agents", json!({}), CALL_TIMEOUT)
    {
        state.agents_json = v;
    }
    let needs_people = has_person_agent(&state.agents_json);
    if !needs_people {
        state.people_overview = None;
    } else if (scope.people || state.people_overview.is_none())
        && let Ok(v) = client.call_timeout("people_overview", json!({}), CALL_TIMEOUT)
    {
        state.people_overview = Some(v);
    }
    if state.agy_running
        && (scope.agy_quota || scope.harnesses || scope.agents)
        && let Ok(answer) = client.call_timeout(
            "harness_call",
            json!({
                "harness": "agy",
                "request": {
                    "method": "live_limits",
                    "params": {"current": {"plan": null, "limits": []}, "config": null, "readings": []}
                }
            }),
            CALL_TIMEOUT,
        )
    {
        state.agy_limits = parse_limits(&answer["limits"], now_ms);
    }
    state
        .agy_limits
        .retain(|l| l.resets_at_ms.is_none_or(|r| r > now_ms));

    let mut next_live_info = HashMap::new();
    let agy = agy_from_limits(state.agy_limits.clone());
    let mut snapshot = {
        let agents_json = &state.agents_json;
        let people_overview = state.people_overview.as_ref();
        let live_info = &state.live_info;
        assemble(
            agents_json,
            people_overview,
            agy,
            |conv_key, live_id| {
                if !scope.agents {
                    let cache_key = info_cache_key(conv_key, live_id);
                    return live_info.get(cache_key).cloned();
                }
                let params = match live_id {
                    Some(id) if !id.is_empty() => json!({"id": id}),
                    _ if !conv_key.is_empty() => json!({"conversation_key": conv_key}),
                    _ => return None,
                };
                let value = client
                    .call_timeout("agent_info", params, INFO_CALL_TIMEOUT)
                    .ok()?;
                let cache_key = info_cache_key(conv_key, live_id);
                if !cache_key.is_empty() {
                    next_live_info.insert(cache_key.to_owned(), value.clone());
                }
                Some(value)
            },
            now_ms,
        )
    };
    if scope.agents {
        state.live_info = next_live_info;
    }

    // Local non-secret cache fallbacks (when no agent of that provider reported them).
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let local_claude = read_claude_local(home.as_deref(), claude_dir.as_deref(), now_ms);
    merge_local_claude(&mut snapshot.claude_accounts, local_claude);

    let state_dir = vendetta_protocol::state_directory();
    snapshot.omp_accounts = read_omp_limits(&state_dir.join("omp-limits.json"), now_ms);

    snapshot
}

/// Pure assembly of [`UsageSnapshot`] from live agents + `agy` state, testable without sockets.
pub fn assemble(
    agents_json: &Value,
    people_overview: Option<&Value>,
    mut agy: AgyUsage,
    mut fetch_info: impl FnMut(&str, Option<&str>) -> Option<Value>,
    now_ms: i64,
) -> UsageSnapshot {
    let people_names = person_display_names(people_overview);
    let live_entries = agents_json["agents"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();

    // Probe at most one live agent per distinct (provider, person, sandbox, worker)
    // so we read coordinator/person logins and Codex rollouts without calling
    // `agent_info` on every open agent.
    type ProbeKey = (String, Option<String>, Option<String>, Option<String>);
    let mut seen_probes: BTreeSet<ProbeKey> = BTreeSet::new();
    let mut probes: Vec<(&Value, String, Option<String>)> = Vec::new();
    for entry in live_entries {
        let provider = entry["provider"].as_str().unwrap_or_default();
        if !matches!(provider, "claude" | "codex" | "omp" | "agy") {
            continue;
        }
        if provider == "agy" && !agy.tiers.is_empty() {
            continue;
        }
        let person = entry["person"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let sandbox = entry["sandbox"]["name"]
            .as_str()
            .or_else(|| entry["sandbox"].as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let worker = entry["worker"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        if !seen_probes.insert((provider.to_owned(), person, sandbox, worker)) {
            continue;
        }
        let conv_key = entry["conversation_key"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let live_id = entry["id"].as_str().map(str::to_owned);
        probes.push((entry, conv_key, live_id));
    }

    let started = Instant::now();
    let mut claude_readings: Vec<AccountReading> = Vec::new();
    let mut codex = CodexUsage::default();
    let mut agy_fallback_limits: Vec<LimitWindow> = Vec::new();

    for (entry, conv_key, live_id) in probes.into_iter().take(MAX_LOGIN_PROBES) {
        let Some(info) = (started.elapsed() < INFO_BUDGET)
            .then(|| fetch_info(&conv_key, live_id.as_deref()))
            .flatten()
        else {
            continue;
        };

        let provider = entry["provider"].as_str().unwrap_or_default();
        let person = entry["person"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let login_source = info["login"]["source"]
            .as_str()
            .or_else(|| {
                info["logins"]
                    .as_array()
                    .and_then(|arr| arr.first())
                    .and_then(|l| l["source"].as_str())
            })
            .map(str::to_owned);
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
            merge_limits(&mut codex.limits, limits);
        } else if provider == "agy" && !limits.is_empty() {
            merge_limits(&mut agy_fallback_limits, limits);
        }
    }

    if agy.tiers.is_empty() && !agy_fallback_limits.is_empty() {
        agy = agy_from_limits(agy_fallback_limits);
    }

    let claude_accounts = group_claude_accounts(claude_readings);

    UsageSnapshot {
        as_of_ms: now_ms,
        claude_accounts,
        agy,
        codex,
        omp_accounts: Vec::new(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_agy_tiers_from_worker_limits() {
        let now = 1_800_000_000_000_i64;
        let raw = json!([
            {
                "name": "Weekly",
                "scope": "Gemini Models",
                "used_percent": 25.0,
                "window_minutes": 10080,
                "resets_at_ms": now + 86_400_000,
                "as_of_ms": now - 5_000
            },
            {
                "name": "5-hour",
                "scope": "Gemini Models",
                "used_percent": 60.0,
                "window_minutes": 300,
                "resets_at_ms": now + 3_600_000,
                "as_of_ms": now - 5_000
            },
            {
                "name": "Weekly",
                "scope": "Claude and GPT models",
                "used_percent": 0.0,
                "window_minutes": 10080,
                "as_of_ms": now - 5_000
            }
        ]);
        let parsed = agy_from_limits(parse_limits(&raw, now));
        assert_eq!(parsed.state, SourceState::Ready);
        assert_eq!(parsed.tiers.len(), 2);
        assert_eq!(parsed.tiers[0].name, "Claude and GPT models");
        assert_eq!(parsed.tiers[0].limits[0].used_percent, 0.0);
        assert_eq!(parsed.tiers[1].name, "Gemini Models");
        assert_eq!(parsed.tiers[1].limits.len(), 2);
        assert_eq!(parsed.tiers[1].limits[0].name, "Weekly");
        assert_eq!(parsed.tiers[1].limits[0].used_percent, 25.0);
        assert_eq!(parsed.tiers[1].limits[1].name, "5-hour");
        assert_eq!(parsed.tiers[1].limits[1].used_percent, 60.0);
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
    fn probes_one_agent_per_distinct_login_and_groups_claude_accounts() {
        let now = 1_800_000_000_000_i64;
        let reset_own = now + 7_200_000;
        let reset_coord = now + 10_800_000;
        let agents = json!({
            "agents": [
                {
                    "id": "a1", "provider": "claude", "title": "first",
                    "conversation_key": "c:a1"
                },
                {
                    "id": "a1b", "provider": "claude", "title": "duplicate host agent",
                    "conversation_key": "c:a1b"
                },
                {
                    "id": "a2", "provider": "claude", "title": "sandbox coordinator",
                    "conversation_key": "c:a2", "sandbox": {"name": "box1"}
                },
                {
                    "id": "a3", "provider": "codex", "title": "Fix HUD",
                    "conversation_key": "c:a3", "person": "ana"
                }
            ]
        });
        let people = json!({
            "people": [
                {"name": "ana", "display_name": "Ana"}
            ]
        });
        let mut probed = Vec::new();
        let snapshot = assemble(
            &agents,
            Some(&people),
            AgyUsage::default(),
            |key, _| {
                probed.push(key.to_owned());
                match key {
                    "c:a1" => Some(json!({
                        "provider": "claude", "plan": "max 20x",
                        "limits": [
                            {"name": "5-hour", "used_percent": 32.0, "window_minutes": 300, "resets_at_ms": reset_own, "as_of_ms": now - 5_000},
                            {"name": "weekly", "used_percent": 55.0, "window_minutes": 10080, "resets_at_ms": reset_own + 86_400_000, "as_of_ms": now - 5_000}
                        ],
                        "login": {"provider": "claude", "source": "own"}
                    })),
                    "c:a2" => Some(json!({
                        "provider": "claude", "plan": "max 5x",
                        "limits": [
                            {"name": "5-hour", "used_percent": 84.0, "window_minutes": 300, "resets_at_ms": reset_coord, "as_of_ms": now - 5_000}
                        ],
                        "login": {"provider": "claude", "source": "coordinator"}
                    })),
                    "c:a3" => Some(json!({
                        "provider": "codex", "plan": "pro",
                        "limits": [
                            {"name": "5-hour", "used_percent": 18.0, "window_minutes": 300, "resets_at_ms": reset_coord, "as_of_ms": now - 20_000}
                        ]
                    })),
                    _ => None,
                }
            },
            now,
        );
        // `c:a1b` was skipped because it shares `(claude, None, None, None)` with `c:a1`.
        assert_eq!(probed, vec!["c:a1", "c:a2", "c:a3"]);
        assert_eq!(snapshot.claude_accounts.len(), 2);
        assert_eq!(snapshot.claude_accounts[0].label, "Owner");
        assert_eq!(snapshot.claude_accounts[1].label, "Coordinator");
        assert_eq!(snapshot.codex.plan.as_deref(), Some("pro"));
        assert_eq!(snapshot.codex.limits.len(), 1);
    }
}
