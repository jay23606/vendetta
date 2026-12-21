//! Data collection for the Usage plugin: reads worker state (`harnesses`,
//! `harness_call`, `list_agents`, `agent_info` for distinct login probes, and
//! `people_overview` only when a login belongs to a person) alongside local
//! non-secret caches (`.claude.json`, `omp-limits.json`). Never reads, stores,
//! or prints tokens, credentials, email addresses, or prompts.

use crate::format;
use crate::model::{
    AccountKey, AccountSource, AgyTier, AgyUsage, ClaudeAccount, CodexUsage, LimitWindow,
    OmpAccount, SourceState, UsageSnapshot,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use vendetta_protocol_rt::Client;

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
    pub default_claude_source: Option<AccountSource>,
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

fn agy_from_limits(limits: Vec<LimitWindow>, harnesses: Vec<String>) -> AgyUsage {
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
        harnesses,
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
    if (scope.agents || scope.harnesses || state.default_claude_source.is_none())
        && let Ok(status) = client.call_timeout("claude_login", json!({}), CALL_TIMEOUT)
    {
        state.default_claude_source = match status["default"]["login"].as_str() {
            Some("coordinator") => Some(AccountSource::Coordinator),
            Some("own") => Some(AccountSource::Own),
            _ => state.default_claude_source,
        };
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
    let agy_harnesses = if state.agy_limits.is_empty() {
        Vec::new()
    } else {
        vec!["Antigravity".to_owned()]
    };
    let agy = agy_from_limits(state.agy_limits.clone(), agy_harnesses);
    let (mut snapshot, host_omp_claude_source) = {
        let agents_json = &state.agents_json;
        let people_overview = state.people_overview.as_ref();
        let live_info = &state.live_info;
        assemble_inner(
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

    // Local non-secret cache fallbacks merged into the same login cards.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let claude_dir = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let state_dir = vendetta_protocol_rt::state_directory();
    merge_local_caches(
        &mut snapshot,
        home.as_deref(),
        claude_dir.as_deref(),
        &state_dir,
        state.default_claude_source.unwrap_or(AccountSource::Own),
        host_omp_claude_source,
        now_ms,
    );

    snapshot
}

/// Pure assembly of [`UsageSnapshot`] from live agents + `agy` state, testable without sockets.
#[cfg(test)]
pub fn assemble(
    agents_json: &Value,
    people_overview: Option<&Value>,
    agy: AgyUsage,
    fetch_info: impl FnMut(&str, Option<&str>) -> Option<Value>,
    now_ms: i64,
) -> UsageSnapshot {
    assemble_inner(agents_json, people_overview, agy, fetch_info, now_ms).0
}

fn assemble_inner(
    agents_json: &Value,
    people_overview: Option<&Value>,
    mut agy: AgyUsage,
    mut fetch_info: impl FnMut(&str, Option<&str>) -> Option<Value>,
    now_ms: i64,
) -> (UsageSnapshot, Option<AccountSource>) {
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
    let mut omp_accounts: Vec<OmpAccount> = Vec::new();
    let mut host_omp_claude_source: Option<AccountSource> = None;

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
        let has_sandbox = entry["sandbox"]["name"]
            .as_str()
            .or_else(|| entry["sandbox"].as_str())
            .is_some_and(|s| !s.is_empty());
        let has_worker = entry["worker"].as_str().is_some_and(|s| !s.is_empty());
        let limits = parse_limits(&info["limits"], now_ms);
        let plan = info["plan"].as_str().and_then(|p| one_line(p, 64));
        let vendor = info["model"]["provider"].as_str().unwrap_or_default();
        let account_key = account_key_from_value(&info);

        if provider == "omp"
            && person.is_none()
            && !has_sandbox
            && !has_worker
            && let Some(src) = login_source_for(&info, "claude")
        {
            host_omp_claude_source = Some(account_source_from_str(&src));
        }

        let login_provider = if provider == "omp" {
            omp_login_provider(vendor)
        } else {
            provider
        };
        let login_source = login_source_for(&info, login_provider);

        let is_claude = provider == "claude"
            || (provider == "omp"
                && matches!(vendor.to_ascii_lowercase().as_str(), "anthropic" | "claude"));
        let is_codex = provider == "codex"
            || (provider == "omp"
                && matches!(
                    vendor.to_ascii_lowercase().as_str(),
                    "openai-codex" | "codex"
                ));
        let is_agy = provider == "agy"
            || (provider == "omp" && vendor.eq_ignore_ascii_case("google-antigravity"));

        if is_claude && (!limits.is_empty() || plan.is_some()) {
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
            let harness = if provider == "omp" {
                "omp"
            } else {
                "Claude Code"
            };
            claude_readings.push(AccountReading {
                source,
                person_label: owner_label,
                plan,
                harnesses: vec![harness.to_owned()],
                account_key,
                limits,
            });
        } else if is_codex && (!limits.is_empty() || plan.is_some()) {
            merge_plan(&mut codex.plan, plan);
            merge_limits(&mut codex.limits, limits);
            add_harness(
                &mut codex.harnesses,
                if provider == "omp" { "omp" } else { "Codex" },
            );
        } else if is_agy && (!limits.is_empty() || plan.is_some()) {
            add_harness(
                &mut agy.harnesses,
                if provider == "omp" {
                    "omp"
                } else {
                    "Antigravity"
                },
            );
            if agy.tiers.is_empty() && !limits.is_empty() {
                merge_limits(&mut agy_fallback_limits, limits);
            }
        } else if provider == "omp" && !vendor.is_empty() && (!limits.is_empty() || plan.is_some())
        {
            let acc = OmpAccount {
                provider: vendor.to_owned(),
                label: format::provider_name(vendor),
                plan,
                as_of_ms: limits.iter().filter_map(|l| l.as_of_ms).max(),
                source: None,
                account_key,
                harnesses: vec!["omp".to_owned()],
                limits,
            };
            merge_standalone_omp(&mut omp_accounts, acc);
        }
    }

    if agy.tiers.is_empty() && !agy_fallback_limits.is_empty() {
        agy = agy_from_limits(agy_fallback_limits, agy.harnesses);
    }

    let claude_accounts = group_claude_accounts(claude_readings);

    (
        UsageSnapshot {
            as_of_ms: now_ms,
            claude_accounts,
            agy,
            codex,
            omp_accounts,
        },
        host_omp_claude_source,
    )
}

fn hash_id(text: Option<&str>) -> Option<u128> {
    let text = text.map(str::trim).filter(|s| !s.is_empty())?;
    let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    for &b in text.as_bytes() {
        hash ^= u128::from(b);
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    Some(hash)
}

fn account_key_from_value(value: &Value) -> AccountKey {
    AccountKey {
        account_hash: hash_id(
            value["account_id"]
                .as_str()
                .or_else(|| value["accountUuid"].as_str())
                .or_else(|| value["accountId"].as_str()),
        ),
        org_hash: hash_id(
            value["org_id"]
                .as_str()
                .or_else(|| value["organizationUuid"].as_str())
                .or_else(|| value["orgId"].as_str()),
        ),
    }
}

fn account_source_from_str(source: &str) -> AccountSource {
    match source.trim().to_ascii_lowercase().as_str() {
        "coordinator" => AccountSource::Coordinator,
        "person" => AccountSource::Person,
        _ => AccountSource::Own,
    }
}

fn omp_login_provider(vendor: &str) -> &'static str {
    let v = vendor.trim().to_ascii_lowercase();
    if matches!(v.as_str(), "anthropic" | "claude") {
        "claude"
    } else if matches!(v.as_str(), "openai-codex" | "codex") {
        "codex"
    } else if v.starts_with("google-") {
        "google"
    } else {
        "native"
    }
}

fn login_source_for(info: &Value, login_provider: &str) -> Option<String> {
    if let Some(arr) = info["logins"].as_array()
        && let Some(src) = arr
            .iter()
            .find(|l| l["provider"].as_str() == Some(login_provider))
            .and_then(|l| l["source"].as_str())
    {
        return Some(src.to_owned());
    }
    if info["login"]["provider"]
        .as_str()
        .is_none_or(|p| p == login_provider)
        && let Some(src) = info["login"]["source"].as_str()
    {
        return Some(src.to_owned());
    }
    info["logins"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|l| l["source"].as_str())
        .map(str::to_owned)
}

fn add_harness(harnesses: &mut Vec<String>, name: &str) {
    if !harnesses.iter().any(|h| h == name) {
        harnesses.push(name.to_owned());
    }
    harnesses.sort_by_key(|h| match h.as_str() {
        "Claude Code" => (0, h.clone()),
        "Antigravity" => (1, h.clone()),
        "Codex" => (2, h.clone()),
        "omp" => (3, h.clone()),
        _ => (4, h.clone()),
    });
}

fn plan_tokens(plan: &str) -> Vec<String> {
    plan.split_whitespace()
        .map(|w| w.to_ascii_lowercase())
        .collect()
}

fn plans_compatible(a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return true;
    };
    let ta = plan_tokens(a);
    let tb = plan_tokens(b);
    if ta.is_empty() || tb.is_empty() || ta == tb {
        return true;
    }
    // `"max"` (as omp reports) matches `"max 20x"` or `"max 5x"` (as Claude Code reports),
    // whereas `"max 5x"` and `"max 20x"` or `"pro"` and `"max"` do not match.
    ta.first() == tb.first() && (ta.len() == 1 || tb.len() == 1)
}

fn merge_plan(target: &mut Option<String>, incoming: Option<String>) {
    let Some(inc) = incoming.filter(|s| !s.trim().is_empty()) else {
        return;
    };
    match target {
        None => *target = Some(inc),
        Some(cur) => {
            if plan_tokens(&inc).len() > plan_tokens(cur).len()
                && plans_compatible(Some(cur), Some(&inc))
            {
                *cur = inc;
            }
        }
    }
}

#[derive(Clone)]
struct AccountReading {
    source: AccountSource,
    person_label: Option<String>,
    plan: Option<String>,
    harnesses: Vec<String>,
    account_key: AccountKey,
    limits: Vec<LimitWindow>,
}

/// Checks whether two limit sets share a non-scoped window whose reset times match.
/// Returns `Some(true)` if they match, `Some(false)` if they conflict, `None` if no common window has reset times.
fn reset_times_match(a: &[LimitWindow], b: &[LimitWindow]) -> Option<bool> {
    const SLACK_MS: i64 = 60_000;
    const CADENCE_MINUTES: u64 = 24 * 60;
    let windows = |limits: &[LimitWindow]| -> Vec<(u64, i64)> {
        limits
            .iter()
            .filter(|l| l.scope.is_none())
            .filter_map(|l| Some((l.window_minutes?, l.resets_at_ms?)))
            .collect()
    };
    let bw = windows(b);
    let (mins, ra, rb) = windows(a)
        .into_iter()
        .filter_map(|(mins, ra)| {
            let (_, rb) = bw.iter().find(|(mb, _)| *mb == mins)?;
            Some((mins, ra, *rb))
        })
        .max_by_key(|&(mins, _, _)| mins)?;
    let apart = (ra - rb).abs();
    let off = if mins >= CADENCE_MINUTES {
        let window = (mins as i64) * 60_000;
        (apart % window).min(window - apart % window)
    } else {
        apart
    };
    Some(off <= SLACK_MS)
}

fn plans_equal_non_empty(a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    let ta = plan_tokens(a);
    let tb = plan_tokens(b);
    !ta.is_empty() && ta == tb
}

fn same_account(a: &AccountReading, b: &AccountReading) -> bool {
    if a.source != b.source || a.person_label != b.person_label {
        return false;
    }
    if let (Some(ka), Some(kb)) = (a.account_key.account_hash, b.account_key.account_hash) {
        return ka == kb;
    }
    if let (Some(oa), Some(ob)) = (a.account_key.org_hash, b.account_key.org_hash)
        && oa != ob
    {
        return false;
    }
    if !plans_compatible(a.plan.as_deref(), b.plan.as_deref()) {
        return false;
    }
    match reset_times_match(&a.limits, &b.limits) {
        Some(matched) => matched,
        None => {
            (a.limits.is_empty() && b.limits.is_empty())
                || plans_equal_non_empty(a.plan.as_deref(), b.plan.as_deref())
        }
    }
}

fn next_claude_identity(
    existing: &[ClaudeAccount],
    source: AccountSource,
    person_label: Option<&str>,
) -> (String, String) {
    let base_label = match source {
        AccountSource::Own => "Owner".to_owned(),
        AccountSource::Coordinator => "Coordinator".to_owned(),
        AccountSource::Person => person_label.unwrap_or("Person").to_owned(),
    };
    let n = existing
        .iter()
        .filter(|a| {
            a.source == source
                && (source != AccountSource::Person
                    || a.label == base_label
                    || a.label.starts_with(&format!("{base_label} ")))
        })
        .count()
        + 1;
    let label = if n == 1 {
        base_label.clone()
    } else {
        format!("{base_label} {n}")
    };
    let id = format!(
        "{}:{}:{}",
        match source {
            AccountSource::Own => "own",
            AccountSource::Coordinator => "coordinator",
            AccountSource::Person => "person",
        },
        base_label.to_lowercase().replace(' ', "-"),
        n
    );
    (id, label)
}

fn sort_claude_accounts(accounts: &mut [ClaudeAccount]) {
    accounts.sort_by_key(|a| match a.source {
        AccountSource::Own => 0,
        AccountSource::Coordinator => 1,
        AccountSource::Person => 2,
    });
}

fn merge_into_claude_account(acc: &mut ClaudeAccount, reading: AccountReading) {
    merge_plan(&mut acc.plan, reading.plan);
    for harness in reading.harnesses {
        add_harness(&mut acc.harnesses, &harness);
    }
    if acc.account_key.account_hash.is_none() {
        acc.account_key.account_hash = reading.account_key.account_hash;
    }
    if acc.account_key.org_hash.is_none() {
        acc.account_key.org_hash = reading.account_key.org_hash;
    }
    merge_limits(&mut acc.limits, reading.limits);
}

fn claude_as_reading(acc: &ClaudeAccount) -> AccountReading {
    AccountReading {
        source: acc.source,
        person_label: (acc.source == AccountSource::Person).then(|| acc.label.clone()),
        plan: acc.plan.clone(),
        harnesses: acc.harnesses.clone(),
        account_key: acc.account_key,
        limits: acc.limits.clone(),
    }
}

fn merge_claude_reading(accounts: &mut Vec<ClaudeAccount>, reading: AccountReading) {
    if let Some(existing) = accounts
        .iter_mut()
        .find(|acc| same_account(&claude_as_reading(acc), &reading))
    {
        merge_into_claude_account(existing, reading);
        return;
    }
    let (id, label) =
        next_claude_identity(accounts, reading.source, reading.person_label.as_deref());
    let mut harnesses = Vec::new();
    for h in reading.harnesses {
        add_harness(&mut harnesses, &h);
    }
    accounts.push(ClaudeAccount {
        id,
        label,
        source: reading.source,
        plan: reading.plan,
        harnesses,
        account_key: reading.account_key,
        limits: reading.limits,
    });
    sort_claude_accounts(accounts);
}

#[derive(Eq, PartialEq, Ord, PartialOrd)]
struct ReadingOrder {
    source_rank: u8,
    person_label: Option<String>,
    missing_account_hash: bool,
    account_hash: Option<u128>,
    missing_org_hash: bool,
    org_hash: Option<u128>,
    missing_plan: bool,
    plan: Vec<String>,
    no_limits: bool,
    limits: Vec<(Option<u64>, Option<i64>, String)>,
    harnesses: Vec<String>,
}

fn reading_sort_key(reading: &AccountReading) -> ReadingOrder {
    let source_rank = match reading.source {
        AccountSource::Own => 0,
        AccountSource::Coordinator => 1,
        AccountSource::Person => 2,
    };
    let plan = reading
        .plan
        .as_deref()
        .map(plan_tokens)
        .filter(|tokens| !tokens.is_empty());
    let mut limits: Vec<_> = reading
        .limits
        .iter()
        .map(|l| (l.window_minutes, l.resets_at_ms, l.name.clone()))
        .collect();
    limits.sort();
    let mut harnesses = reading.harnesses.clone();
    harnesses.sort();
    ReadingOrder {
        source_rank,
        person_label: reading.person_label.clone(),
        missing_account_hash: reading.account_key.account_hash.is_none(),
        account_hash: reading.account_key.account_hash,
        missing_org_hash: reading.account_key.org_hash.is_none(),
        org_hash: reading.account_key.org_hash,
        missing_plan: plan.is_none(),
        plan: plan.unwrap_or_default(),
        no_limits: reading.limits.is_empty(),
        limits,
        harnesses,
    }
}

fn group_claude_accounts(mut readings: Vec<AccountReading>) -> Vec<ClaudeAccount> {
    // Sort by (account_key, plan) so grouping is independent of agent order.
    readings.sort_by_key(reading_sort_key);
    let mut accounts = Vec::new();
    for reading in readings {
        merge_claude_reading(&mut accounts, reading);
    }
    accounts
}

fn merge_standalone_omp(accounts: &mut Vec<OmpAccount>, incoming: OmpAccount) {
    if let Some(existing) = accounts
        .iter_mut()
        .find(|acc| acc.provider.eq_ignore_ascii_case(&incoming.provider))
    {
        merge_plan(&mut existing.plan, incoming.plan);
        existing.as_of_ms = existing.as_of_ms.max(incoming.as_of_ms);
        for h in incoming.harnesses {
            add_harness(&mut existing.harnesses, &h);
        }
        merge_limits(&mut existing.limits, incoming.limits);
    } else {
        accounts.push(incoming);
    }
}

fn merge_omp_anthropic(
    accounts: &mut Vec<ClaudeAccount>,
    acc: OmpAccount,
    default_claude_source: AccountSource,
    host_omp_claude_source: Option<AccountSource>,
) {
    if let Some(hash) = acc.account_key.account_hash
        && let Some(existing) = accounts
            .iter_mut()
            .find(|a| a.account_key.account_hash == Some(hash))
    {
        merge_into_claude_account(
            existing,
            AccountReading {
                source: existing.source,
                person_label: None,
                plan: acc.plan,
                harnesses: acc.harnesses,
                account_key: acc.account_key,
                limits: acc.limits,
            },
        );
        return;
    }

    // If omp-limits.json did not explicitly tag a source, check whether its reset
    // windows uniquely identify one existing non-person Claude account (e.g. Coordinator vs Owner).
    if acc.source.is_none() {
        let mut matches = accounts.iter().enumerate().filter(|(_, existing)| {
            existing.source != AccountSource::Person
                && plans_compatible(existing.plan.as_deref(), acc.plan.as_deref())
                && reset_times_match(&existing.limits, &acc.limits) == Some(true)
        });
        if let (Some((idx, _)), None) = (matches.next(), matches.next()) {
            let source = accounts[idx].source;
            merge_into_claude_account(
                &mut accounts[idx],
                AccountReading {
                    source,
                    person_label: None,
                    plan: acc.plan,
                    harnesses: acc.harnesses,
                    account_key: acc.account_key,
                    limits: acc.limits,
                },
            );
            return;
        }
    }

    let source = acc
        .source
        .or(host_omp_claude_source)
        .unwrap_or(default_claude_source);
    merge_claude_reading(
        accounts,
        AccountReading {
            source,
            person_label: None,
            plan: acc.plan,
            harnesses: acc.harnesses,
            account_key: acc.account_key,
            limits: acc.limits,
        },
    );
}

/// Merges local `.claude.json` and `omp-limits.json` caches into `snapshot` by login.
pub fn merge_local_caches(
    snapshot: &mut UsageSnapshot,
    home: Option<&Path>,
    claude_dir: Option<&Path>,
    state_dir: &Path,
    default_claude_source: AccountSource,
    host_omp_claude_source: Option<AccountSource>,
    now_ms: i64,
) {
    for loc in read_claude_local(home, claude_dir, now_ms) {
        merge_claude_reading(
            &mut snapshot.claude_accounts,
            AccountReading {
                source: loc.source,
                person_label: None,
                plan: loc.plan,
                harnesses: loc.harnesses,
                account_key: loc.account_key,
                limits: loc.limits,
            },
        );
    }

    let omp = read_omp_limits(&state_dir.join("omp-limits.json"), now_ms);
    merge_omp_accounts(snapshot, omp, default_claude_source, host_omp_claude_source);
}

/// Routes parsed `omp-limits.json` entries into the matching login cards.
pub fn merge_omp_accounts(
    snapshot: &mut UsageSnapshot,
    omp: Vec<OmpAccount>,
    default_claude_source: AccountSource,
    host_omp_claude_source: Option<AccountSource>,
) {
    for acc in omp {
        let provider_lc = acc.provider.trim().to_ascii_lowercase();
        match provider_lc.as_str() {
            "anthropic" | "claude" => {
                merge_omp_anthropic(
                    &mut snapshot.claude_accounts,
                    acc,
                    default_claude_source,
                    host_omp_claude_source,
                );
            }
            "openai-codex" | "codex" => {
                merge_plan(&mut snapshot.codex.plan, acc.plan);
                merge_limits(&mut snapshot.codex.limits, acc.limits);
                add_harness(&mut snapshot.codex.harnesses, "omp");
            }
            "google-antigravity" => {
                add_harness(&mut snapshot.agy.harnesses, "omp");
                if snapshot.agy.tiers.is_empty() && !acc.limits.is_empty() {
                    let from_omp = agy_from_limits(acc.limits, snapshot.agy.harnesses.clone());
                    snapshot.agy.state = from_omp.state;
                    snapshot.agy.as_of_ms = snapshot.agy.as_of_ms.max(from_omp.as_of_ms);
                    snapshot.agy.tiers = from_omp.tiers;
                } else {
                    for lim in acc.limits {
                        if let Some(tier) = snapshot
                            .agy
                            .tiers
                            .iter_mut()
                            .find(|t| lim.scope.as_deref() == Some(t.name.as_str()))
                        {
                            merge_limits(&mut tier.limits, vec![lim]);
                        }
                    }
                }
            }
            _ => merge_standalone_omp(&mut snapshot.omp_accounts, acc),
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
        let Some(known) = limits.iter_mut().find(|l| {
            l.scope == reading.scope
                && (l.name.eq_ignore_ascii_case(&reading.name)
                    || (l.window_minutes.is_some() && l.window_minutes == reading.window_minutes))
        }) else {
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
    let account_key = account_key_from_value(account);
    Some(ClaudeAccount {
        id: "own:owner:1".into(),
        label: "Owner".into(),
        source: AccountSource::Own,
        plan,
        harnesses: vec!["Claude Code".into()],
        account_key,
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
        let source = account["source"].as_str().map(account_source_from_str);
        let account_key = account_key_from_value(account);
        accounts.push(OmpAccount {
            provider: provider.clone(),
            label: format::provider_name(provider),
            plan,
            as_of_ms,
            source,
            account_key,
            harnesses: vec!["omp".into()],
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
        let parsed = agy_from_limits(parse_limits(&raw, now), vec!["Antigravity".into()]);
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

    #[test]
    fn omp_and_claude_code_on_one_account_merge_into_one_card() {
        let now = 1_800_000_000_000_i64;
        let reset_5h = now + 7_200_000;
        let reset_7d = now + 3 * 86_400_000;
        let agents = json!({
            "agents": [
                {"id": "c1", "provider": "claude", "conversation_key": "k:claude"},
                {"id": "o1", "provider": "omp", "conversation_key": "k:omp"}
            ]
        });
        let snapshot = assemble(
            &agents,
            None,
            AgyUsage::default(),
            |key, _| match key {
                "k:omp" => Some(json!({
                    "provider": "omp",
                    "model": {"id": "claude-opus-4-6", "name": "Claude Opus", "provider": "anthropic"},
                    "plan": "max",
                    "limits": [
                        {"name": "5-hour", "used_percent": 47.0, "window_minutes": 300, "resets_at_ms": reset_5h, "as_of_ms": now - 5_000}
                    ],
                    "logins": [
                        {"provider": "claude", "source": "own"},
                        {"provider": "native", "source": "own"}
                    ]
                })),
                "k:claude" => Some(json!({
                    "provider": "claude",
                    "plan": "max 20x",
                    "limits": [
                        {"name": "5-hour", "used_percent": 39.0, "window_minutes": 300, "resets_at_ms": reset_5h, "as_of_ms": now - 60_000},
                        {"name": "weekly", "used_percent": 68.0, "window_minutes": 10080, "resets_at_ms": reset_7d, "as_of_ms": now - 60_000}
                    ],
                    "login": {"provider": "claude", "source": "own"}
                })),
                _ => None,
            },
            now,
        );

        assert_eq!(snapshot.claude_accounts.len(), 1);
        assert!(snapshot.omp_accounts.is_empty());
        let acc = &snapshot.claude_accounts[0];
        assert_eq!(acc.label, "Owner");
        assert_eq!(acc.plan.as_deref(), Some("max 20x"));
        assert_eq!(acc.harnesses, vec!["Claude Code", "omp"]);
        assert_eq!(acc.limits.len(), 2);
        let five_hour = acc.limits.iter().find(|l| l.name == "5-hour").unwrap();
        assert_eq!(five_hour.used_percent, 47.0);

        let built = crate::page::build(&snapshot, now);
        let nodes = built["nodes"].as_object().unwrap();
        assert_eq!(
            nodes["cards"]["children"],
            json!(["card:claude:own:owner:1"])
        );
        assert_eq!(
            nodes["card:claude:own:owner:1"]["title"],
            "Claude · Owner · Max 20x"
        );
        assert_eq!(nodes["h:claude:0"]["text"], "Claude Code, omp");
    }

    #[test]
    fn local_caches_merge_omp_anthropic_and_codex_by_login_and_keep_distinct_keys() {
        let now = 1_800_000_000_000_i64;
        let reset_own_5h = now + 7_200_000;
        let reset_own_7d = now + 3 * 86_400_000;
        let reset_coord_5h = now + 10_800_000;
        let dir = tempfile::tempdir().unwrap();
        let claude_dir = dir.path().join("claude");
        let state_dir = dir.path().join("state");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();

        let reset_own_5h_rfc = chrono::DateTime::from_timestamp_millis(reset_own_5h)
            .unwrap()
            .to_rfc3339();
        let reset_own_7d_rfc = chrono::DateTime::from_timestamp_millis(reset_own_7d)
            .unwrap()
            .to_rfc3339();
        std::fs::write(
            claude_dir.join(".claude.json"),
            json!({
                "oauthAccount": {
                    "accountUuid": "acct-own-1",
                    "organizationUuid": "org-own-1",
                    "organizationType": "claude_max",
                    "organizationRateLimitTier": "default_claude_max_20x"
                },
                "cachedUsageUtilization": {
                    "accountUuid": "acct-own-1",
                    "fetchedAtMs": now - 60_000,
                    "utilization": {
                        "five_hour": {"utilization": 39.0, "resets_at": reset_own_5h_rfc},
                        "seven_day": {"utilization": 61.0, "resets_at": reset_own_7d_rfc}
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        // omp-limits.json has anthropic (matching Owner's reset time, fresher reading),
        // openai-codex (merges into Codex), and openai (its own API key card).
        std::fs::write(
            state_dir.join("omp-limits.json"),
            json!({
                "anthropic": {
                    "plan": "max",
                    "as_of_ms": now - 5_000,
                    "limits": [
                        {"window_minutes": 300, "used_percent": 44.0, "resets_at_ms": reset_own_5h}
                    ]
                },
                "openai-codex": {
                    "plan": "pro",
                    "as_of_ms": now - 5_000,
                    "limits": [
                        {"window_minutes": 300, "used_percent": 25.0, "resets_at_ms": reset_own_5h}
                    ]
                },
                "openai": {
                    "as_of_ms": now - 5_000,
                    "limits": [
                        {"window_minutes": 43200, "used_percent": 12.0, "resets_at_ms": reset_own_7d}
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();

        let mut snapshot = UsageSnapshot {
            as_of_ms: now,
            claude_accounts: vec![ClaudeAccount {
                id: "coordinator:coordinator:1".into(),
                label: "Coordinator".into(),
                source: AccountSource::Coordinator,
                plan: Some("max 5x".into()),
                harnesses: vec!["Claude Code".into()],
                account_key: AccountKey::default(),
                limits: vec![LimitWindow {
                    name: "5-hour".into(),
                    scope: None,
                    used_percent: 84.0,
                    window_minutes: Some(300),
                    resets_at_ms: Some(reset_coord_5h),
                    as_of_ms: Some(now - 10_000),
                }],
            }],
            codex: CodexUsage {
                plan: Some("pro".into()),
                harnesses: vec!["Codex".into()],
                limits: vec![LimitWindow {
                    name: "5-hour".into(),
                    scope: None,
                    used_percent: 20.0,
                    window_minutes: Some(300),
                    resets_at_ms: Some(reset_own_5h),
                    as_of_ms: Some(now - 30_000),
                }],
            },
            ..UsageSnapshot::default()
        };

        merge_local_caches(
            &mut snapshot,
            None,
            Some(&claude_dir),
            &state_dir,
            AccountSource::Own,
            None,
            now,
        );

        assert_eq!(snapshot.claude_accounts.len(), 2);
        let own = &snapshot.claude_accounts[0];
        assert_eq!(own.label, "Owner");
        assert_eq!(own.plan.as_deref(), Some("max 20x"));
        assert_eq!(own.harnesses, vec!["Claude Code", "omp"]);
        assert_eq!(
            own.limits
                .iter()
                .find(|l| l.name == "5-hour")
                .unwrap()
                .used_percent,
            44.0
        );
        let coord = &snapshot.claude_accounts[1];
        assert_eq!(coord.label, "Coordinator");
        assert_eq!(coord.harnesses, vec!["Claude Code"]);

        assert_eq!(snapshot.codex.harnesses, vec!["Codex", "omp"]);
        assert_eq!(snapshot.codex.limits[0].used_percent, 25.0);

        assert_eq!(snapshot.omp_accounts.len(), 1);
        assert_eq!(snapshot.omp_accounts[0].provider, "openai");
        assert_eq!(snapshot.omp_accounts[0].label, "OpenAI");
        assert_eq!(snapshot.omp_accounts[0].harnesses, vec!["omp"]);
    }

    #[test]
    fn omp_on_coordinator_proxy_routes_to_coordinator_card_not_owner() {
        let now = 1_800_000_000_000_i64;
        let reset_own = now + 7_200_000;
        let reset_coord = now + 10_800_000;
        let dir = tempfile::tempdir().unwrap();
        let claude_dir = dir.path().join("claude");
        let state_dir = dir.path().join("state");
        std::fs::create_dir_all(&claude_dir).unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();

        let reset_own_rfc = chrono::DateTime::from_timestamp_millis(reset_own)
            .unwrap()
            .to_rfc3339();
        std::fs::write(
            claude_dir.join(".claude.json"),
            json!({
                "oauthAccount": {
                    "accountUuid": "acct-own-1",
                    "organizationType": "claude_max",
                    "organizationRateLimitTier": "default_claude_max_20x"
                },
                "cachedUsageUtilization": {
                    "accountUuid": "acct-own-1",
                    "fetchedAtMs": now - 10_000,
                    "utilization": {
                        "five_hour": {"utilization": 22.0, "resets_at": reset_own_rfc}
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        std::fs::write(
            state_dir.join("omp-limits.json"),
            json!({
                "anthropic": {
                    "plan": "max",
                    "as_of_ms": now - 5_000,
                    "limits": [
                        {"window_minutes": 300, "used_percent": 77.0, "resets_at_ms": reset_coord}
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();

        let mut snapshot = UsageSnapshot {
            as_of_ms: now,
            ..UsageSnapshot::default()
        };
        merge_local_caches(
            &mut snapshot,
            None,
            Some(&claude_dir),
            &state_dir,
            AccountSource::Coordinator,
            None,
            now,
        );

        assert_eq!(snapshot.claude_accounts.len(), 2);
        assert_eq!(snapshot.claude_accounts[0].label, "Owner");
        assert_eq!(snapshot.claude_accounts[0].harnesses, vec!["Claude Code"]);
        assert_eq!(snapshot.claude_accounts[1].label, "Coordinator");
        assert_eq!(snapshot.claude_accounts[1].harnesses, vec!["omp"]);
        assert_eq!(snapshot.claude_accounts[1].limits[0].used_percent, 77.0);
    }

    #[test]
    fn second_claude_login_without_limits_stays_separate_from_owner() {
        let now = 1_800_000_000_000_i64;
        let reset_own = now + 7_200_000;
        let agents = json!({
            "agents": [
                {"id": "c1", "provider": "claude", "conversation_key": "k:owner"},
                {"id": "o1", "provider": "omp", "conversation_key": "k:second"}
            ]
        });
        let snapshot = assemble(
            &agents,
            None,
            AgyUsage::default(),
            |key, _| match key {
                "k:owner" => Some(json!({
                    "provider": "claude",
                    "plan": "max 20x",
                    "limits": [
                        {"name": "5-hour", "used_percent": 32.0, "window_minutes": 300, "resets_at_ms": reset_own, "as_of_ms": now - 5_000}
                    ],
                    "login": {"provider": "claude", "source": "own"}
                })),
                "k:second" => Some(json!({
                    "provider": "omp",
                    "model": {"id": "claude-opus-4-6", "name": "Claude Opus", "provider": "anthropic"},
                    "plan": "max",
                    "limits": [],
                    "logins": [{"provider": "claude", "source": "own"}]
                })),
                _ => None,
            },
            now,
        );
        assert_eq!(snapshot.claude_accounts.len(), 2);
        assert_eq!(snapshot.claude_accounts[0].label, "Owner");
        assert_eq!(snapshot.claude_accounts[1].label, "Owner 2");

        // Neither having limits still merges when plans are compatible, and equal
        // non-empty plans also merge without reset times.
        let bare_a = AccountReading {
            source: AccountSource::Own,
            person_label: None,
            plan: Some("max 20x".into()),
            harnesses: vec!["Claude Code".into()],
            account_key: AccountKey::default(),
            limits: vec![],
        };
        let bare_b = AccountReading {
            plan: Some("max".into()),
            harnesses: vec!["omp".into()],
            ..bare_a.clone()
        };
        assert!(same_account(&bare_a, &bare_b));
        let limited_same_plan = AccountReading {
            limits: vec![LimitWindow {
                name: "5-hour".into(),
                scope: None,
                used_percent: 10.0,
                window_minutes: Some(300),
                resets_at_ms: Some(reset_own),
                as_of_ms: None,
            }],
            ..bare_a.clone()
        };
        assert!(same_account(&bare_a, &limited_same_plan));
    }

    #[test]
    fn claude_grouping_is_independent_of_agent_order() {
        let now = 1_800_000_000_000_i64;
        let reset_a = now + 7_200_000;
        let reset_b = now + 10_800_000;
        let info_for = |key: &str| match key {
            "k:acct1" => Some(json!({
                "provider": "claude",
                "account_id": "acct-alpha",
                "plan": "max 20x",
                "limits": [
                    {"name": "5-hour", "used_percent": 15.0, "window_minutes": 300, "resets_at_ms": reset_a}
                ],
                "login": {"provider": "claude", "source": "own"}
            })),
            "k:acct2" => Some(json!({
                "provider": "claude",
                "account_id": "acct-beta",
                "plan": "max 20x",
                "limits": [
                    {"name": "5-hour", "used_percent": 65.0, "window_minutes": 300, "resets_at_ms": reset_b}
                ],
                "login": {"provider": "claude", "source": "own"}
            })),
            "k:unkeyed" => Some(json!({
                "provider": "omp",
                "model": {"id": "claude-opus-4-6", "name": "Claude Opus", "provider": "anthropic"},
                "plan": "max 20x",
                "limits": [],
                "logins": [{"provider": "claude", "source": "own"}]
            })),
            _ => None,
        };
        let forward = assemble(
            &json!({
                "agents": [
                    {"id": "a1", "provider": "claude", "conversation_key": "k:acct1", "sandbox": {"name": "s1"}},
                    {"id": "a2", "provider": "claude", "conversation_key": "k:acct2", "sandbox": {"name": "s2"}},
                    {"id": "o1", "provider": "omp", "conversation_key": "k:unkeyed"}
                ]
            }),
            None,
            AgyUsage::default(),
            |key, _| info_for(key),
            now,
        );
        let reverse = assemble(
            &json!({
                "agents": [
                    {"id": "a2", "provider": "claude", "conversation_key": "k:acct2", "sandbox": {"name": "s2"}},
                    {"id": "o1", "provider": "omp", "conversation_key": "k:unkeyed"},
                    {"id": "a1", "provider": "claude", "conversation_key": "k:acct1", "sandbox": {"name": "s1"}}
                ]
            }),
            None,
            AgyUsage::default(),
            |key, _| info_for(key),
            now,
        );

        assert_eq!(forward.claude_accounts.len(), 2);
        assert_eq!(forward.claude_accounts, reverse.claude_accounts);
    }
}
