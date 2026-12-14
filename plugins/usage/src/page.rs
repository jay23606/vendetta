//! Builds the Usage plugin UI page (`usage`) and its throttled `nav` contribution.

use crate::format;
use crate::model::{
    AccountSource, AgentConsumer, AgyUsage, ClaudeAccount, CodexUsage, LimitWindow, LoginShare,
    OmpAccount, ProxySourceStatus, SourceState, TokenTotals, UsageSnapshot,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub const PAGE: &str = "usage";
const MAX_KEY: usize = 200;
const MAX_AGENTS_SHOWN: usize = 60;
const WARN_PCT: f64 = 80.0;
const ALARM_PCT: f64 = 95.0;

fn node_key(prefix: &str, name: &str) -> String {
    let key = format!("{prefix}:{name}");
    if key.len() <= MAX_KEY && !key.chars().any(char::is_control) {
        return key;
    }
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{prefix}#{hash:016x}")
}

fn limit_tone(used_percent: f64) -> Option<&'static str> {
    if used_percent >= ALARM_PCT {
        Some("alarm")
    } else if used_percent >= WARN_PCT {
        Some("ask")
    } else {
        None
    }
}

fn max_tone(a: Option<&'static str>, b: Option<&'static str>) -> Option<&'static str> {
    match (a, b) {
        (Some("alarm"), _) | (_, Some("alarm")) => Some("alarm"),
        (Some("ask"), _) | (_, Some("ask")) => Some("ask"),
        _ => a.or(b),
    }
}

fn with_tone(mut node: Value, tone: Option<&str>) -> Value {
    if let Some(tone) = tone {
        node["tone"] = json!(tone);
    }
    node
}

fn compact_title(limit: &LimitWindow) -> String {
    match limit.window_minutes {
        Some(300) => "5h".into(),
        Some(10080) => "Wk".into(),
        Some(1440) => "Day".into(),
        _ => {
            let lower = limit.name.to_ascii_lowercase();
            if lower.contains("5-hour") || lower.contains("5h") {
                "5h".into()
            } else if lower.contains("week") {
                "Wk".into()
            } else {
                limit.name.chars().take(4).collect()
            }
        }
    }
}

fn limit_label(limit: &LimitWindow, prefix: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(p) = prefix.filter(|p| !p.is_empty()) {
        parts.push(p.to_owned());
    }
    parts.push(format::plan_name(&limit.name));
    if let Some(scope) = &limit.scope
        && !parts.iter().any(|p| p == scope)
    {
        parts.push(scope.clone());
    }
    parts.join(" · ")
}

fn limit_caption(limit: &LimitWindow, now_ms: i64) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(resets) = limit.resets_at_ms {
        let label = format::resets_in(resets, now_ms);
        let clock = format::clock(resets, now_ms);
        if !clock.is_empty() && resets > now_ms {
            parts.push(format!("{label} ({clock})"));
        } else {
            parts.push(label);
        }
    }
    if let Some(as_of) = limit.as_of_ms {
        parts.push(format!("as of {}", format::ago(as_of, now_ms)));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn meter(title: &str, used_percent: f64, caption: Option<String>, tone: Option<&str>) -> Value {
    let mut node = json!({
        "kind": "meter",
        "title": title,
        "value": format::round3(used_percent / 100.0),
        "text": format::percent(used_percent),
    });
    if let Some(caption) = caption {
        node["caption"] = json!(caption);
    }
    with_tone(node, tone)
}

fn compact_meter(limit: &LimitWindow) -> Value {
    with_tone(
        json!({
            "kind": "meter",
            "style": "compact",
            "title": compact_title(limit),
            "value": format::round3(limit.used_percent / 100.0),
            "text": format::percent(limit.used_percent),
        }),
        limit_tone(limit.used_percent),
    )
}

fn today_totals_for<'a>(agents: impl Iterator<Item = &'a AgentConsumer>) -> (usize, TokenTotals) {
    let mut sessions = 0usize;
    let mut totals = TokenTotals::default();
    for a in agents {
        if let Some(session) = &a.session {
            sessions += 1;
            totals.add(session);
        }
    }
    (sessions, totals)
}

fn totals_caption(sessions: usize, totals: &TokenTotals) -> Option<String> {
    if sessions == 0 || (totals.total() == 0 && totals.cost_usd.is_none()) {
        return None;
    }
    let mut parts = vec![format!(
        "Today: {} tokens across {}",
        format::tokens(totals.total()),
        format::count(sessions, "session", "sessions")
    )];
    let mut breakdown = vec![
        format!("{} in", format::tokens(totals.input)),
        format!("{} out", format::tokens(totals.output)),
    ];
    if totals.cache_read > 0 {
        breakdown.push(format!("{} cached", format::tokens(totals.cache_read)));
    }
    if let Some(cost) = totals.cost_usd.filter(|c| *c > 0.0) {
        breakdown.push(format::dollars(cost));
    }
    parts.push(format!("({})", breakdown.join(" · ")));
    Some(parts.join(" "))
}

fn build_claude(
    nodes: &mut Map<String, Value>,
    accounts: &[ClaudeAccount],
    proxy_sources: &[ProxySourceStatus],
    agents: &[AgentConsumer],
    now_ms: i64,
) -> Option<String> {
    let claude_agents: Vec<&AgentConsumer> = agents
        .iter()
        .filter(|a| a.provider == "claude" || a.model_vendor.as_deref() == Some("Claude"))
        .collect();
    let claude_proxies: Vec<&ProxySourceStatus> = proxy_sources
        .iter()
        .filter(|p| p.provider == "claude")
        .collect();
    if accounts.is_empty() && claude_proxies.is_empty() && claude_agents.is_empty() {
        return None;
    }

    let mut children = Vec::new();
    let mut section_tone: Option<&'static str> = None;
    let mut newest_as_of: Option<i64> = None;

    for (idx, account) in accounts.iter().enumerate() {
        let mut account_limits = account.limits.clone();
        // Order 5-hour first, then weekly, then scoped.
        account_limits.sort_by_key(|l| {
            (
                l.scope.is_some(),
                l.window_minutes.unwrap_or(u64::MAX),
                l.name.clone(),
            )
        });
        for l in &account_limits {
            section_tone = max_tone(section_tone, limit_tone(l.used_percent));
            if let Some(at) = l.as_of_ms {
                newest_as_of = Some(newest_as_of.map_or(at, |prev| prev.max(at)));
            }
        }
        if accounts.len() > 1 || account.source != AccountSource::Own {
            let heading_key = format!("claude:acct:{idx}");
            let plan = account
                .plan
                .as_deref()
                .map(|p| format!(" · {}", format::plan_name(p)))
                .unwrap_or_default();
            nodes.insert(
                heading_key.clone(),
                json!({"kind": "text", "style": "kicker", "text": format!("{}{plan}", account.label)}),
            );
            children.push(heading_key);
        }
        let mut cells = Vec::new();
        for (l_idx, limit) in account_limits.iter().enumerate() {
            let key = format!("m:claude:{idx}:{l_idx}");
            nodes.insert(
                key.clone(),
                meter(
                    &limit_label(limit, None),
                    limit.used_percent,
                    limit_caption(limit, now_ms),
                    limit_tone(limit.used_percent),
                ),
            );
            cells.push(key);
        }
        if !cells.is_empty() {
            let grid_key = format!("claude:grid:{idx}");
            nodes.insert(
                grid_key.clone(),
                json!({"kind": "grid", "min_width": 30, "children": cells}),
            );
            children.push(grid_key);
        }
    }

    if !claude_proxies.is_empty() {
        let rows: Vec<Value> = claude_proxies
            .iter()
            .map(|p| {
                let state = if let Some(err) = &p.error {
                    err.clone()
                } else if !p.present {
                    "Not logged in".into()
                } else if p.refresh.as_deref() == Some("failed") {
                    "Refresh failed".into()
                } else if let Some(synced) = p.synced.as_deref().filter(|s| *s != "off") {
                    format!("Logged in ({synced})")
                } else {
                    "Logged in".into()
                };
                let expires = p
                    .expires_ms
                    .filter(|_| p.present)
                    .map(|ms| format::resets_in(ms as i64, now_ms).replace("resets ", ""))
                    .unwrap_or_else(|| "—".into());
                let refreshed = p
                    .refreshed_ms
                    .filter(|ms| *ms > 0)
                    .map(|ms| format::ago(ms as i64, now_ms))
                    .unwrap_or_else(|| "—".into());
                let mut row = json!({"cells": [p.label, state, expires, refreshed]});
                if p.error.is_some() || !p.present || p.refresh.as_deref() == Some("failed") {
                    row["tone"] = json!("alarm");
                }
                row
            })
            .collect();
        if claude_proxies
            .iter()
            .any(|p| p.error.is_some() || !p.present || p.refresh.as_deref() == Some("failed"))
        {
            section_tone = max_tone(section_tone, Some("ask"));
        }
        let tbl_key = "claude:proxies".to_owned();
        nodes.insert(
            tbl_key.clone(),
            json!({
                "kind": "table",
                "title": "Shared proxy logins",
                "columns": [
                    {"label": "Source"},
                    {"label": "Status"},
                    {"label": "Expires", "align": "end", "narrow": false},
                    {"label": "Refreshed", "align": "end"}
                ],
                "rows": rows
            }),
        );
        children.push(tbl_key);
    }

    let (sessions, totals) = today_totals_for(claude_agents.into_iter());
    if let Some(cap) = totals_caption(sessions, &totals) {
        let key = "claude:today".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "text": cap}),
        );
        children.push(key);
    } else if children.is_empty() {
        let key = "claude:empty".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "tone": "muted", "text": "No Claude limits cached yet"}),
        );
        children.push(key);
    }

    let mut trailing = Vec::new();
    if let Some(primary) = accounts.first() {
        for (i, limit) in primary
            .limits
            .iter()
            .filter(|l| l.scope.is_none())
            .take(2)
            .enumerate()
        {
            let key = format!("g:claude:{i}");
            nodes.insert(key.clone(), compact_meter(limit));
            trailing.push(key);
        }
    }

    let mut sub_parts = Vec::new();
    if let Some(plan) = accounts
        .first()
        .and_then(|a| a.plan.as_deref())
        .map(format::plan_name)
    {
        sub_parts.push(plan);
    }
    if !accounts.is_empty() {
        sub_parts.push(format::count(accounts.len(), "account", "accounts"));
    }
    if claude_proxies.iter().any(|p| p.present) {
        sub_parts.push("proxy active".into());
    }
    if let Some(as_of) = newest_as_of {
        sub_parts.push(format!("as of {}", format::ago(as_of, now_ms)));
    }
    let subtitle = if sub_parts.is_empty() {
        "Not recorded yet".into()
    } else {
        sub_parts.join(" · ")
    };

    let mut section = json!({
        "kind": "section",
        "title": "Claude",
        "subtitle": subtitle,
        "children": children,
        "facets": {"provider": ["claude"]},
    });
    if !trailing.is_empty() {
        section["trailing"] = json!(trailing);
    }
    let section = with_tone(section, section_tone);
    nodes.insert("sec:claude".into(), section);
    Some("sec:claude".into())
}

fn build_agy(
    nodes: &mut Map<String, Value>,
    agy: &AgyUsage,
    proxy_sources: &[ProxySourceStatus],
    agents: &[AgentConsumer],
    now_ms: i64,
) -> Option<String> {
    let agy_agents: Vec<&AgentConsumer> = agents
        .iter()
        .filter(|a| a.provider == "agy" || a.model_vendor.as_deref() == Some("Gemini"))
        .collect();
    let agy_proxies: Vec<&ProxySourceStatus> = proxy_sources
        .iter()
        .filter(|p| p.provider == "agy")
        .collect();
    if agy.tiers.is_empty()
        && agy.state == SourceState::Unchecked
        && agy_proxies.is_empty()
        && agy_agents.is_empty()
    {
        return None;
    }

    let mut children = Vec::new();
    let mut section_tone: Option<&'static str> = None;
    let mut busiest_5h: Option<&LimitWindow> = None;
    let mut busiest_wk: Option<&LimitWindow> = None;

    for (t_idx, tier) in agy.tiers.iter().enumerate() {
        let heading = format!("agy:tier:{t_idx}");
        nodes.insert(
            heading.clone(),
            json!({"kind": "text", "style": "kicker", "text": tier.name}),
        );
        children.push(heading);

        if let Some(models) = &tier.models {
            let models_key = format!("agy:models:{t_idx}");
            nodes.insert(
                models_key.clone(),
                json!({"kind": "text", "style": "caption", "tone": "muted", "text": models}),
            );
            children.push(models_key);
        }

        let mut cells = Vec::new();
        let mut sorted = tier.limits.clone();
        sorted.sort_by_key(|l| l.window_minutes.unwrap_or(u64::MAX));
        for (l_idx, limit) in sorted.iter().enumerate() {
            section_tone = max_tone(section_tone, limit_tone(limit.used_percent));
            let key = format!("m:agy:{t_idx}:{l_idx}");
            nodes.insert(
                key.clone(),
                meter(
                    &limit.name,
                    limit.used_percent,
                    limit_caption(limit, now_ms),
                    limit_tone(limit.used_percent),
                ),
            );
            cells.push(key);
        }
        for limit in &tier.limits {
            if limit.window_minutes == Some(300)
                && busiest_5h.is_none_or(|b| limit.used_percent > b.used_percent)
            {
                busiest_5h = Some(limit);
            } else if limit.window_minutes == Some(10080)
                && busiest_wk.is_none_or(|b| limit.used_percent > b.used_percent)
            {
                busiest_wk = Some(limit);
            }
        }
        if !cells.is_empty() {
            let grid_key = format!("agy:grid:{t_idx}");
            nodes.insert(
                grid_key.clone(),
                json!({"kind": "grid", "min_width": 30, "children": cells}),
            );
            children.push(grid_key);
        }
    }

    if agy.tiers.is_empty()
        && let Some(note) = &agy.note
    {
        let key = "agy:note".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "tone": "muted", "text": note}),
        );
        children.push(key);
    }

    let (sessions, totals) = today_totals_for(agy_agents.into_iter());
    if let Some(cap) = totals_caption(sessions, &totals) {
        let key = "agy:today".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "text": cap}),
        );
        children.push(key);
    }

    let mut trailing = Vec::new();
    for (idx, limit) in [busiest_5h, busiest_wk].into_iter().flatten().enumerate() {
        let key = format!("g:agy:{idx}");
        nodes.insert(key.clone(), compact_meter(limit));
        trailing.push(key);
    }

    let mut sub_parts = Vec::new();
    if !agy.tiers.is_empty() {
        sub_parts.push(format::count(agy.tiers.len(), "model tier", "model tiers"));
    } else if agy.state == SourceState::Unchecked {
        sub_parts.push("Checking quota…".into());
    } else {
        sub_parts.push("Unavailable".into());
    }
    if let Some(as_of) = agy.as_of_ms {
        sub_parts.push(format!("as of {}", format::ago(as_of, now_ms)));
    }
    let subtitle = sub_parts.join(" · ");

    let mut section = json!({
        "kind": "section",
        "title": "Antigravity",
        "subtitle": subtitle,
        "children": children,
        "facets": {"provider": ["agy"]},
    });
    if !trailing.is_empty() {
        section["trailing"] = json!(trailing);
    }
    if agy.state == SourceState::Unavailable && agy.tiers.is_empty() {
        section["tone"] = json!("muted");
    } else {
        section = with_tone(section, section_tone);
    }
    nodes.insert("sec:agy".into(), section);
    Some("sec:agy".into())
}

fn build_codex(
    nodes: &mut Map<String, Value>,
    codex: &CodexUsage,
    proxy_sources: &[ProxySourceStatus],
    agents: &[AgentConsumer],
    now_ms: i64,
) -> Option<String> {
    let codex_agents: Vec<&AgentConsumer> = agents
        .iter()
        .filter(|a| a.provider == "codex" || a.model_vendor.as_deref() == Some("OpenAI"))
        .collect();
    let codex_proxies: Vec<&ProxySourceStatus> = proxy_sources
        .iter()
        .filter(|p| p.provider == "codex")
        .collect();
    if codex.limits.is_empty()
        && codex.plan.is_none()
        && !codex.credits_unlimited
        && codex.credits_balance.is_none()
        && codex_proxies.is_empty()
        && codex_agents.is_empty()
    {
        return None;
    }

    let mut children = Vec::new();
    let mut section_tone: Option<&'static str> = None;
    let mut newest_as_of: Option<i64> = None;
    let mut cells = Vec::new();

    for (idx, limit) in codex.limits.iter().enumerate() {
        section_tone = max_tone(section_tone, limit_tone(limit.used_percent));
        if let Some(at) = limit.as_of_ms {
            newest_as_of = Some(newest_as_of.map_or(at, |prev| prev.max(at)));
        }
        let key = format!("m:codex:{idx}");
        nodes.insert(
            key.clone(),
            meter(
                &limit_label(limit, None),
                limit.used_percent,
                limit_caption(limit, now_ms),
                limit_tone(limit.used_percent),
            ),
        );
        cells.push(key);
    }
    if !cells.is_empty() {
        let grid_key = "codex:grid".to_owned();
        nodes.insert(
            grid_key.clone(),
            json!({"kind": "grid", "min_width": 30, "children": cells}),
        );
        children.push(grid_key);
    }

    let (sessions, totals) = today_totals_for(codex_agents.into_iter());
    if let Some(cap) = totals_caption(sessions, &totals) {
        let key = "codex:today".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "text": cap}),
        );
        children.push(key);
    } else if children.is_empty() {
        let key = "codex:empty".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "tone": "muted", "text": "No Codex limits recorded yet"}),
        );
        children.push(key);
    }

    let mut trailing = Vec::new();
    for (idx, limit) in codex
        .limits
        .iter()
        .filter(|l| l.scope.is_none())
        .take(2)
        .enumerate()
    {
        let key = format!("g:codex:{idx}");
        nodes.insert(key.clone(), compact_meter(limit));
        trailing.push(key);
    }

    let mut sub_parts = Vec::new();
    if let Some(plan) = &codex.plan {
        sub_parts.push(format!("{} plan", format::plan_name(plan)));
    }
    if codex.credits_unlimited {
        sub_parts.push("Unlimited credits".into());
    } else if let Some(bal) = &codex.credits_balance {
        sub_parts.push(format!("{bal} credits"));
    }
    if let Some(as_of) = newest_as_of {
        sub_parts.push(format!("as of {}", format::ago(as_of, now_ms)));
    }
    let subtitle = if sub_parts.is_empty() {
        "Session tokens recorded".into()
    } else {
        sub_parts.join(" · ")
    };

    let mut section = json!({
        "kind": "section",
        "title": "Codex",
        "subtitle": subtitle,
        "children": children,
        "facets": {"provider": ["codex"]},
    });
    if !trailing.is_empty() {
        section["trailing"] = json!(trailing);
    }
    nodes.insert("sec:codex".into(), with_tone(section, section_tone));
    Some("sec:codex".into())
}

fn build_omp(
    nodes: &mut Map<String, Value>,
    omp_accounts: &[OmpAccount],
    agents: &[AgentConsumer],
    now_ms: i64,
) -> Option<String> {
    let omp_agents: Vec<&AgentConsumer> = agents.iter().filter(|a| a.provider == "omp").collect();
    if omp_accounts.is_empty() && omp_agents.is_empty() {
        return None;
    }

    let mut children = Vec::new();
    let mut section_tone: Option<&'static str> = None;
    let mut newest_as_of: Option<i64> = None;
    let mut all_limits: Vec<&LimitWindow> = Vec::new();
    let mut cells = Vec::new();

    for (a_idx, account) in omp_accounts.iter().enumerate() {
        if let Some(at) = account.as_of_ms {
            newest_as_of = Some(newest_as_of.map_or(at, |prev| prev.max(at)));
        }
        let prefix = account
            .plan
            .as_deref()
            .map(|p| format!("{} ({})", account.label, format::plan_name(p)))
            .unwrap_or_else(|| account.label.clone());
        for (l_idx, limit) in account.limits.iter().enumerate() {
            section_tone = max_tone(section_tone, limit_tone(limit.used_percent));
            all_limits.push(limit);
            let key = format!("m:omp:{a_idx}:{l_idx}");
            nodes.insert(
                key.clone(),
                meter(
                    &limit_label(limit, Some(&prefix)),
                    limit.used_percent,
                    limit_caption(limit, now_ms),
                    limit_tone(limit.used_percent),
                ),
            );
            cells.push(key);
        }
    }
    if !cells.is_empty() {
        let grid_key = "omp:grid".to_owned();
        nodes.insert(
            grid_key.clone(),
            json!({"kind": "grid", "min_width": 30, "children": cells}),
        );
        children.push(grid_key);
    }

    let (sessions, totals) = today_totals_for(omp_agents.into_iter());
    if let Some(cap) = totals_caption(sessions, &totals) {
        let key = "omp:today".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "text": cap}),
        );
        children.push(key);
    } else if children.is_empty() {
        let key = "omp:empty".to_owned();
        nodes.insert(
            key.clone(),
            json!({"kind": "text", "style": "caption", "tone": "muted", "text": "No omp limits cached"}),
        );
        children.push(key);
    }

    let mut trailing = Vec::new();
    all_limits.sort_by(|a, b| b.used_percent.total_cmp(&a.used_percent));
    for (idx, limit) in all_limits.into_iter().take(2).enumerate() {
        let key = format!("g:omp:{idx}");
        nodes.insert(key.clone(), compact_meter(limit));
        trailing.push(key);
    }

    let mut sub_parts = Vec::new();
    if !omp_accounts.is_empty() {
        sub_parts.push(format::count(
            omp_accounts.len(),
            "recorded provider",
            "recorded providers",
        ));
    }
    if let Some(as_of) = newest_as_of {
        sub_parts.push(format!("as of {}", format::ago(as_of, now_ms)));
    }
    let subtitle = if sub_parts.is_empty() {
        "Session tokens recorded".into()
    } else {
        sub_parts.join(" · ")
    };

    let mut section = json!({
        "kind": "section",
        "title": "omp",
        "subtitle": subtitle,
        "children": children,
        "facets": {"provider": ["omp"]},
    });
    if !trailing.is_empty() {
        section["trailing"] = json!(trailing);
    }
    nodes.insert("sec:omp".into(), with_tone(section, section_tone));
    Some("sec:omp".into())
}

fn share_state_label(state: &str) -> String {
    match state {
        "active" => "Active".into(),
        "ready" => "Ready".into(),
        "waiting" => "Waiting".into(),
        "refused" => "Refused".into(),
        "error" => "Error".into(),
        "unavailable" => "Unavailable".into(),
        "granted" => "Granted".into(),
        other => format::plan_name(other),
    }
}

fn build_shares(
    nodes: &mut Map<String, Value>,
    shares: &[LoginShare],
    now_ms: i64,
) -> Option<String> {
    if shares.is_empty() {
        return None;
    }

    let total_tokens: u64 = shares.iter().map(LoginShare::total_tokens).sum();
    let total_requests: u64 = shares.iter().map(|s| s.requests).sum();

    // Aggregate per person for the share meters.
    let mut by_person: BTreeMap<String, (u64, u64, String)> = BTreeMap::new();
    for s in shares {
        let group = s.person.clone().unwrap_or_else(|| s.label.clone());
        let entry = by_person
            .entry(group)
            .or_insert_with(|| (0, 0, s.login_source.clone()));
        entry.0 = entry.0.saturating_add(s.total_tokens());
        entry.1 = entry.1.saturating_add(s.requests);
    }

    let mut children = Vec::new();
    if total_tokens > 0 || total_requests > 0 {
        let mut cells = Vec::new();
        let mut sorted: Vec<(String, u64, u64, String)> = by_person
            .into_iter()
            .filter(|(_, (tok, req, _))| *tok > 0 || *req > 0)
            .map(|(name, (tok, req, src))| (name, tok, req, src))
            .collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
        for (idx, (person, tok, req, src)) in sorted.into_iter().take(12).enumerate() {
            let pct = if total_tokens > 0 {
                (tok as f64 / total_tokens as f64) * 100.0
            } else {
                (req as f64 / total_requests.max(1) as f64) * 100.0
            };
            let source_label = if src == "coordinator" {
                "coordinator"
            } else {
                "this worker"
            };
            let cap = format!(
                "{} tokens · {} · {source_label}",
                format::tokens(tok),
                format::count(req as usize, "req", "reqs")
            );
            let key = format!("m:share:{idx}");
            nodes.insert(key.clone(), meter(&person, pct, Some(cap), None));
            cells.push(key);
        }
        if !cells.is_empty() {
            let grid_key = "shares:grid".to_owned();
            nodes.insert(
                grid_key.clone(),
                json!({"kind": "grid", "min_width": 30, "children": cells}),
            );
            children.push(grid_key);
        }
    }

    let rows: Vec<Value> = shares
        .iter()
        .take(64)
        .map(|s| {
            let tok = s.total_tokens();
            let share_pct = if total_tokens > 0 && tok > 0 {
                format::percent((tok as f64 / total_tokens as f64) * 100.0)
            } else if total_requests > 0 && s.requests > 0 {
                format::percent((s.requests as f64 / total_requests as f64) * 100.0)
            } else {
                "—".into()
            };
            let login = if s.login_source == "coordinator" {
                "Coordinator"
            } else {
                "This worker"
            };
            let state = if let Some(err) = &s.error {
                format!("{}: {err}", share_state_label(&s.state))
            } else {
                share_state_label(&s.state)
            };
            let last_used = s
                .last_used_ms
                .map(|ms| format::ago(ms, now_ms))
                .unwrap_or_else(|| "—".into());
            let mut row = json!({
                "cells": [
                    s.label,
                    login,
                    state,
                    format::whole(s.requests),
                    format::tokens(tok),
                    share_pct,
                    last_used,
                ]
            });
            if matches!(s.state.as_str(), "error" | "refused" | "unavailable") {
                row["tone"] = json!("alarm");
            } else if s.requests == 0 && s.state == "granted" {
                row["tone"] = json!("muted");
            }
            row
        })
        .collect();

    let table_key = "shares:table".to_owned();
    nodes.insert(
        table_key.clone(),
        json!({
            "kind": "table",
            "title": "Login share breakdown",
            "columns": [
                {"label": "Person / Target"},
                {"label": "Login", "narrow": false},
                {"label": "State", "narrow": false},
                {"label": "Reqs", "align": "end", "narrow": false},
                {"label": "Tokens", "align": "end"},
                {"label": "Share", "align": "end"},
                {"label": "Last used", "align": "end", "narrow": false}
            ],
            "rows": rows
        }),
    );
    children.push(table_key);

    let mut people_set = BTreeSet::new();
    for s in shares {
        if let Some(p) = &s.person {
            people_set.insert(p.as_str());
        }
    }
    let mut sub_parts = Vec::new();
    if !people_set.is_empty() {
        sub_parts.push(format::count(people_set.len(), "person", "people"));
    }
    sub_parts.push(format::count(shares.len(), "target", "targets"));
    if total_tokens > 0 {
        sub_parts.push(format!("{} proxied tokens", format::tokens(total_tokens)));
    }
    let has_err = shares
        .iter()
        .any(|s| matches!(s.state.as_str(), "error" | "refused" | "unavailable"));

    let mut section = json!({
        "kind": "section",
        "title": "Shared logins",
        "subtitle": sub_parts.join(" · "),
        "children": children,
    });
    if has_err {
        section["tone"] = json!("ask");
    }
    nodes.insert("sec:shares".into(), section);
    Some("sec:shares".into())
}

fn context_cell(agent: &AgentConsumer) -> Value {
    let Some(ctx) = agent.context else {
        return json!("—");
    };
    if let Some(pct) = ctx.percent() {
        let mut cell = json!({"text": format!("{pct}%"), "mono": true});
        if pct >= 85 {
            cell["tone"] = json!("alarm");
        } else if pct >= 60 {
            cell["tone"] = json!("ask");
        }
        cell
    } else {
        json!(format::tokens(ctx.used))
    }
}

fn build_consumers(
    nodes: &mut Map<String, Value>,
    agents: &[AgentConsumer],
    _now_ms: i64,
) -> String {
    let live_count = agents.iter().filter(|a| a.live).count();
    let (_, totals) = today_totals_for(agents.iter());
    let mut sub_parts = vec![
        format!("{live_count} live"),
        format!("{} today", agents.len()),
    ];
    if totals.total() > 0 {
        sub_parts.push(format!("{} tokens", format::tokens(totals.total())));
    }
    if let Some(cost) = totals.cost_usd.filter(|c| *c > 0.0) {
        sub_parts.push(format::dollars(cost));
    }

    if agents.is_empty() {
        nodes.insert(
            "consumers:empty".into(),
            json!({
                "kind": "empty",
                "title": "No agent usage recorded today",
                "text": "Start or message an agent to track live context and token consumption."
            }),
        );
        nodes.insert(
            "sec:consumers".into(),
            json!({
                "kind": "section",
                "title": "Top consumers",
                "subtitle": "0 live · 0 today",
                "children": ["consumers:empty"]
            }),
        );
        return "sec:consumers".into();
    }

    let mut children = Vec::new();

    // Top 10 leaderboard table across all projects.
    let top_rows: Vec<Value> = agents
        .iter()
        .take(10)
        .map(|a| {
            let tok = if a.supported {
                if let Some(s) = &a.session {
                    format::tokens(s.total())
                } else {
                    "—".into()
                }
            } else {
                "n/a".into()
            };
            let proj = match &a.team {
                Some(team) => format!("{} · {team}", a.project),
                None => a.project.clone(),
            };
            let mut row = json!({
                "cells": [
                    a.title,
                    {"text": proj, "faint": true},
                    {"text": format::provider_name(&a.provider), "faint": true},
                    context_cell(a),
                    tok,
                ]
            });
            if !a.live {
                row["tone"] = json!("muted");
            }
            row
        })
        .collect();
    nodes.insert(
        "consumers:top".into(),
        json!({
            "kind": "table",
            "title": "Top now & today",
            "columns": [
                {"label": "Agent"},
                {"label": "Project / Team", "narrow": false},
                {"label": "Provider", "narrow": false},
                {"label": "Context", "align": "end"},
                {"label": "Tokens", "align": "end"}
            ],
            "rows": top_rows
        }),
    );
    children.push("consumers:top".into());

    // Group agents by project, sorted by total project tokens descending.
    let mut by_project: BTreeMap<String, Vec<&AgentConsumer>> = BTreeMap::new();
    for agent in agents.iter().take(MAX_AGENTS_SHOWN) {
        by_project
            .entry(agent.project.clone())
            .or_default()
            .push(agent);
    }
    let mut projects: Vec<(String, Vec<&AgentConsumer>, u64)> = by_project
        .into_iter()
        .map(|(project, group)| {
            let sum: u64 = group.iter().map(|a| a.total_tokens()).sum();
            (project, group, sum)
        })
        .collect();
    projects.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));

    for (project, group, sum) in projects {
        let mut proj_providers = BTreeSet::new();
        let mut proj_live = BTreeSet::new();
        let mut proj_cost = 0.0_f64;
        let mut has_cost = false;
        let mut row_keys = Vec::new();

        for (idx, a) in group.iter().enumerate() {
            proj_providers.insert(a.provider.as_str());
            proj_live.insert(if a.live { "live" } else { "today" });
            if let Some(c) = a.session.as_ref().and_then(|s| s.cost_usd) {
                proj_cost += c;
                has_cost = true;
            }
            let r_key = node_key("agent", &format!("{project}:{idx}:{}", a.conversation_key));
            let mut kicker_parts = vec![
                format::provider_name(&a.provider),
                if a.live { "Live" } else { "Today" }.to_owned(),
            ];
            if let Some(team) = &a.team {
                kicker_parts.push(format!("Team: {team}"));
            }
            let mut spans = Vec::new();
            if let Some(s) = &a.session {
                spans.push(
                    json!({"text": format!("{} tokens", format::tokens(s.total())), "mono": true}),
                );
            }
            if let Some(ctx) = a.context {
                if let Some(pct) = ctx.percent() {
                    let mut span = json!({"text": format!("ctx {pct}%"), "mono": true});
                    if pct >= 85 {
                        span["tone"] = json!("alarm");
                    } else if pct >= 60 {
                        span["tone"] = json!("ask");
                    }
                    spans.push(span);
                } else {
                    spans.push(
                        json!({"text": format!("ctx {}", format::tokens(ctx.used)), "mono": true}),
                    );
                }
            }
            if let Some(cost) = a
                .session
                .as_ref()
                .and_then(|s| s.cost_usd)
                .filter(|c| *c > 0.0)
            {
                spans.push(json!({"text": format::dollars(cost), "mono": true, "faint": true}));
            }
            if let Some(model) = &a.model {
                spans.push(json!({"text": model, "faint": true}));
            }
            if let Some(as_of) = a.as_of_ms {
                spans.push(json!({"time": as_of, "style": "age"}));
            }
            let detail = if !a.supported {
                "Usage not recorded by this provider".to_owned()
            } else if let Some(s) = &a.session {
                let mut parts = vec![
                    format!("{} in", format::tokens(s.input)),
                    format!("{} out", format::tokens(s.output)),
                ];
                if s.cache_read > 0 {
                    parts.push(format!("{} cached", format::tokens(s.cache_read)));
                }
                if s.cache_write > 0 {
                    parts.push(format!("{} write", format::tokens(s.cache_write)));
                }
                parts.push(format::count(s.responses as usize, "turn", "turns"));
                parts.join(" · ")
            } else {
                "No session tokens recorded yet".to_owned()
            };

            let row_tone = if a.state == "limited" {
                Some("alarm")
            } else if a.context.and_then(|c| c.percent()).is_some_and(|p| p >= 85) {
                Some("ask")
            } else if a.live && a.state == "running" {
                Some("ok")
            } else if !a.live {
                Some("muted")
            } else {
                None
            };

            let mut search_terms = vec![
                a.title.clone(),
                a.project.clone(),
                format::provider_name(&a.provider),
            ];
            if let Some(team) = &a.team {
                search_terms.push(team.clone());
            }
            if let Some(model) = &a.model {
                search_terms.push(model.clone());
            }

            let mut row = json!({
                "kind": "row",
                "kicker": kicker_parts.join(" · "),
                "title": a.title,
                "project": {"name": a.project},
                "spans": spans,
                "text": detail,
                "facets": {
                    "provider": [a.provider],
                    "project": [a.project],
                    "live": [if a.live { "live" } else { "today" }],
                },
                "search": search_terms,
            });
            if !a.conversation_key.is_empty() {
                row["chat_key"] = json!(a.conversation_key);
                row["on"] = json!({"navigate": {"chat": {}}});
            }
            nodes.insert(r_key.clone(), with_tone(row, row_tone));
            row_keys.push(r_key);
        }

        let mut proj_sub = vec![format::count(group.len(), "agent", "agents")];
        if sum > 0 {
            proj_sub.push(format!("{} tokens", format::tokens(sum)));
        }
        if has_cost && proj_cost > 0.0 {
            proj_sub.push(format::dollars(proj_cost));
        }
        let sec_key = node_key("proj", &project);
        nodes.insert(
            sec_key.clone(),
            json!({
                "kind": "section",
                "title": project,
                "subtitle": proj_sub.join(" · "),
                "children": row_keys,
                "facets": {
                    "provider": proj_providers.into_iter().collect::<Vec<_>>(),
                    "project": [project],
                    "live": proj_live.into_iter().collect::<Vec<_>>(),
                }
            }),
        );
        children.push(sec_key);
    }

    nodes.insert(
        "sec:consumers".into(),
        json!({
            "kind": "section",
            "title": "Top consumers",
            "subtitle": sub_parts.join(" · "),
            "children": children,
        }),
    );
    "sec:consumers".into()
}

/// Builds the full `ui_set_page` payload for `snapshot`.
pub fn build(snapshot: &UsageSnapshot, now_ms: i64) -> Value {
    let mut nodes = Map::new();

    // Refresh button in header trailing.
    nodes.insert(
        "refresh".into(),
        json!({
            "kind": "button",
            "label": "Refresh",
            "style": "secondary",
            "on": {"action": "refresh"}
        }),
    );

    // Notices for high limits, limited agents, or proxy errors.
    let mut notices = Vec::new();
    for (idx, acc) in snapshot.claude_accounts.iter().enumerate() {
        for (l_idx, limit) in acc.limits.iter().enumerate() {
            if let Some(tone) = limit_tone(limit.used_percent) {
                let key = format!("notice:claude:{idx}:{l_idx}");
                let reset = limit
                    .resets_at_ms
                    .map(|ms| format!(" · {}", format::resets_in(ms, now_ms)))
                    .unwrap_or_default();
                nodes.insert(
                    key.clone(),
                    json!({
                        "kind": "notice",
                        "kicker": format!("Claude · {}", acc.label),
                        "text": format!("{} {} used{reset}", format::plan_name(&limit.name), format::percent(limit.used_percent)),
                        "tone": tone,
                    }),
                );
                notices.push(key);
            }
        }
    }
    for (t_idx, tier) in snapshot.agy.tiers.iter().enumerate() {
        for (l_idx, limit) in tier.limits.iter().enumerate() {
            if let Some(tone) = limit_tone(limit.used_percent) {
                let key = format!("notice:agy:{t_idx}:{l_idx}");
                let reset = limit
                    .resets_at_ms
                    .map(|ms| format!(" · {}", format::resets_in(ms, now_ms)))
                    .unwrap_or_default();
                nodes.insert(
                    key.clone(),
                    json!({
                        "kind": "notice",
                        "kicker": format!("Antigravity · {}", tier.name),
                        "text": format!("{} {} used{reset}", limit.name, format::percent(limit.used_percent)),
                        "tone": tone,
                    }),
                );
                notices.push(key);
            }
        }
    }
    for (idx, limit) in snapshot.codex.limits.iter().enumerate() {
        if let Some(tone) = limit_tone(limit.used_percent) {
            let key = format!("notice:codex:{idx}");
            let reset = limit
                .resets_at_ms
                .map(|ms| format!(" · {}", format::resets_in(ms, now_ms)))
                .unwrap_or_default();
            nodes.insert(
                key.clone(),
                json!({
                    "kind": "notice",
                    "kicker": "Codex",
                    "text": format!("{} {} used{reset}", format::plan_name(&limit.name), format::percent(limit.used_percent)),
                    "tone": tone,
                }),
            );
            notices.push(key);
        }
    }
    for (idx, a) in snapshot
        .agents
        .iter()
        .filter(|a| a.live && a.state == "limited")
        .enumerate()
    {
        let key = format!("notice:limited:{idx}");
        let reset = a
            .limit_resets_ms
            .map(|ms| format::resets_in(ms, now_ms))
            .unwrap_or_else(|| "usage limit reached".into());
        let mut n = json!({
            "kind": "notice",
            "kicker": "Agent limited",
            "text": format!("{} · {reset}", a.title),
            "tone": "alarm",
            "project": {"name": a.project},
        });
        if !a.conversation_key.is_empty() {
            n["chat_key"] = json!(a.conversation_key);
            n["on"] = json!({"navigate": {"chat": {}}});
        }
        nodes.insert(key.clone(), n);
        notices.push(key);
    }
    nodes.insert(
        "notices".into(),
        json!({"kind": "list", "style": "notices", "children": notices}),
    );

    // Provider sections.
    let mut provider_keys = Vec::new();
    if let Some(k) = build_claude(
        &mut nodes,
        &snapshot.claude_accounts,
        &snapshot.proxy_sources,
        &snapshot.agents,
        now_ms,
    ) {
        provider_keys.push(k);
    }
    if let Some(k) = build_agy(
        &mut nodes,
        &snapshot.agy,
        &snapshot.proxy_sources,
        &snapshot.agents,
        now_ms,
    ) {
        provider_keys.push(k);
    }
    if let Some(k) = build_codex(
        &mut nodes,
        &snapshot.codex,
        &snapshot.proxy_sources,
        &snapshot.agents,
        now_ms,
    ) {
        provider_keys.push(k);
    }
    if let Some(k) = build_omp(&mut nodes, &snapshot.omp_accounts, &snapshot.agents, now_ms) {
        provider_keys.push(k);
    }

    let shares_key = build_shares(&mut nodes, &snapshot.shares, now_ms);
    let consumers_key = build_consumers(&mut nodes, &snapshot.agents, now_ms);

    // Filter bar facets.
    let mut providers_seen = BTreeSet::new();
    for k in &provider_keys {
        if let Some(id) = k.strip_prefix("sec:") {
            providers_seen.insert(id.to_owned());
        }
    }
    for a in &snapshot.agents {
        if !a.provider.is_empty() {
            providers_seen.insert(a.provider.clone());
        }
    }
    let mut projects_seen = BTreeSet::new();
    for a in &snapshot.agents {
        projects_seen.insert(a.project.clone());
    }
    let mut facets = Vec::new();
    if providers_seen.len() > 1 {
        let options: Vec<Value> = providers_seen
            .iter()
            .map(|p| json!({"value": p, "label": format::provider_name(p), "provider": p}))
            .collect();
        facets.push(
            json!({"id": "provider", "label": "Provider", "style": "chips", "options": options}),
        );
    }
    if projects_seen.len() > 1 {
        let options: Vec<Value> = projects_seen
            .iter()
            .map(|p| json!({"value": p, "label": p, "project": {"name": p}}))
            .collect();
        facets.push(
            json!({"id": "project", "label": "Project", "style": "menu", "options": options}),
        );
    }
    if snapshot.agents.iter().any(|a| a.live) && snapshot.agents.iter().any(|a| !a.live) {
        facets.push(json!({
            "id": "live",
            "label": "All activity",
            "style": "toggle",
            "options": [{"value": "live", "label": "Live only"}]
        }));
    }

    let mut top_children = vec!["head".to_owned(), "notices".to_owned()];
    if !facets.is_empty() {
        nodes.insert(
            "filters".into(),
            json!({"kind": "filter_bar", "facets": facets}),
        );
        top_children.push("filters".into());
    }
    if !provider_keys.is_empty() {
        nodes.insert(
            "providers".into(),
            json!({"kind": "stack", "axis": "column", "children": provider_keys}),
        );
        top_children.push("providers".into());
    }
    if let Some(k) = shares_key {
        top_children.push(k);
    }
    top_children.push(consumers_key);

    // Header subtitle.
    let (_, totals) = today_totals_for(snapshot.agents.iter());
    let live_count = snapshot.agents.iter().filter(|a| a.live).count();
    let mut head_parts = Vec::new();
    let clock = format::clock(snapshot.as_of_ms, now_ms);
    if !clock.is_empty() {
        head_parts.push(format!("As of {clock}"));
    }
    if let Some((peak, _)) = peak_limit(snapshot) {
        head_parts.push(format!("peak {}", format::percent(peak)));
    }
    if live_count > 0 {
        head_parts.push(format!("{live_count} live"));
    }
    if totals.total() > 0 {
        head_parts.push(format!("{} tokens today", format::tokens(totals.total())));
    }
    let subtitle = if head_parts.is_empty() {
        "Measuring…".into()
    } else {
        head_parts.join(" · ")
    };

    nodes.insert(
        "head".into(),
        json!({
            "kind": "header",
            "title": "Usage",
            "subtitle": subtitle,
            "search": true,
            "search_label": "Search agents, projects, accounts",
            "trailing": ["refresh"],
        }),
    );
    nodes.insert(
        "top".into(),
        json!({"kind": "stack", "axis": "column", "children": top_children}),
    );

    json!({
        "page": PAGE,
        "title": "Usage",
        "root": "top",
        "nodes": nodes,
    })
}

/// Highest utilization percent across all active provider windows, and whether any agent is limited.
fn peak_limit(snapshot: &UsageSnapshot) -> Option<(f64, bool)> {
    let limited_agent = snapshot
        .agents
        .iter()
        .any(|a| a.live && a.state == "limited");
    let peak = snapshot
        .claude_accounts
        .iter()
        .flat_map(|a| &a.limits)
        .chain(snapshot.agy.tiers.iter().flat_map(|t| &t.limits))
        .chain(snapshot.codex.limits.iter())
        .chain(snapshot.omp_accounts.iter().flat_map(|a| &a.limits))
        .map(|l| l.used_percent)
        .filter(|v| v.is_finite())
        .max_by(f64::total_cmp);
    peak.map(|p| (p, limited_agent))
        .or_else(|| limited_agent.then_some((100.0, true)))
}

fn contribution(peak: Option<f64>, tone: Option<&str>) -> Value {
    let mut entry = json!({
        "id": PAGE,
        "slot": "nav",
        "label": "Usage",
        "icon": {"symbol": "chart"},
        "order": 45,
        "on": {"page": PAGE},
    });
    if let Some(pct) = peak {
        entry["status"] = with_tone(json!({"text": format::percent(pct)}), tone);
    }
    entry
}

/// Throttled nav contribution so minor fluctuations do not resend contributions to every client.
#[derive(Default)]
pub struct Nav {
    shown: Option<(Option<f64>, Option<&'static str>, Instant)>,
}

impl Nav {
    const STEP: f64 = 5.0;
    const GAP: Duration = Duration::from_secs(10);
    const HOLD: Duration = Duration::from_secs(60);

    pub fn next(&mut self, snapshot: &UsageSnapshot, now: Instant) -> Option<Value> {
        let (peak, limited) = match peak_limit(snapshot) {
            Some((p, lim)) => (Some(p), lim),
            None => (None, false),
        };
        let tone = if limited {
            Some("alarm")
        } else {
            peak.and_then(limit_tone)
        };
        let publish = match self.shown {
            None => true,
            Some((prev_peak, prev_tone, at)) => {
                prev_tone != tone
                    || prev_peak.is_none() != peak.is_none()
                    || match (prev_peak, peak) {
                        (Some(a), Some(b)) => {
                            let diff = (a - b).abs();
                            (diff >= Self::STEP && at.elapsed() >= Self::GAP)
                                || (diff >= 1.0 && at.elapsed() >= Self::HOLD)
                        }
                        _ => false,
                    }
            }
        };
        publish.then(|| {
            self.shown = Some((peak, tone, now));
            contribution(peak, tone)
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::model::*;

    pub fn sample_snapshot() -> UsageSnapshot {
        let now = 1_800_000_000_000_i64;
        UsageSnapshot {
            as_of_ms: now,
            claude_accounts: vec![
                ClaudeAccount {
                    id: "own:owner:1".into(),
                    label: "Owner".into(),
                    source: AccountSource::Own,
                    plan: Some("max 20x".into()),
                    limits: vec![
                        LimitWindow {
                            name: "5-hour".into(),
                            scope: None,
                            used_percent: 42.0,
                            window_minutes: Some(300),
                            resets_at_ms: Some(now + 2 * 3_600_000 + 14 * 60_000),
                            as_of_ms: Some(now - 120_000),
                        },
                        LimitWindow {
                            name: "weekly".into(),
                            scope: None,
                            used_percent: 68.0,
                            window_minutes: Some(10080),
                            resets_at_ms: Some(now + 3 * 86_400_000),
                            as_of_ms: Some(now - 120_000),
                        },
                        LimitWindow {
                            name: "weekly".into(),
                            scope: Some("Opus".into()),
                            used_percent: 31.0,
                            window_minutes: Some(10080),
                            resets_at_ms: Some(now + 3 * 86_400_000),
                            as_of_ms: Some(now - 120_000),
                        },
                    ],
                },
                ClaudeAccount {
                    id: "coordinator:coordinator:1".into(),
                    label: "Coordinator".into(),
                    source: AccountSource::Coordinator,
                    plan: Some("max 5x".into()),
                    limits: vec![
                        LimitWindow {
                            name: "5-hour".into(),
                            scope: None,
                            used_percent: 84.0,
                            window_minutes: Some(300),
                            resets_at_ms: Some(now + 45 * 60_000),
                            as_of_ms: Some(now - 60_000),
                        },
                        LimitWindow {
                            name: "weekly".into(),
                            scope: None,
                            used_percent: 51.0,
                            window_minutes: Some(10080),
                            resets_at_ms: Some(now + 5 * 86_400_000),
                            as_of_ms: Some(now - 60_000),
                        },
                    ],
                },
            ],
            proxy_sources: vec![
                ProxySourceStatus {
                    id: "own:claude".into(),
                    label: "This worker".into(),
                    provider: "claude".into(),
                    present: true,
                    expires_ms: Some((now + 3_600_000) as u64),
                    refreshed_ms: Some((now - 180_000) as u64),
                    refresh: Some("ok".into()),
                    synced: Some("holder".into()),
                    ..ProxySourceStatus::default()
                },
                ProxySourceStatus {
                    id: "coordinator:claude".into(),
                    label: "Coordinator".into(),
                    provider: "claude".into(),
                    present: true,
                    expires_ms: Some((now + 5_400_000) as u64),
                    refreshed_ms: Some((now - 300_000) as u64),
                    refresh: Some("ok".into()),
                    synced: Some("follower".into()),
                    ..ProxySourceStatus::default()
                },
            ],
            agy: AgyUsage {
                state: SourceState::Ready,
                as_of_ms: Some(now - 90_000),
                note: None,
                tiers: vec![
                    AgyTier {
                        name: "Gemini Models".into(),
                        models: Some("Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen".into()),
                        limits: vec![
                            LimitWindow {
                                name: "5-hour".into(),
                                scope: Some("Gemini Models".into()),
                                used_percent: 14.0,
                                window_minutes: Some(300),
                                resets_at_ms: Some(now + 4 * 3_600_000),
                                as_of_ms: Some(now - 90_000),
                            },
                            LimitWindow {
                                name: "Weekly".into(),
                                scope: Some("Gemini Models".into()),
                                used_percent: 29.0,
                                window_minutes: Some(10080),
                                resets_at_ms: Some(now + 6 * 86_400_000),
                                as_of_ms: Some(now - 90_000),
                            },
                        ],
                    },
                    AgyTier {
                        name: "Claude and GPT models".into(),
                        models: Some("Claude Opus 5.5, Claude Sonnet 5.5".into()),
                        limits: vec![
                            LimitWindow {
                                name: "5-hour".into(),
                                scope: Some("Claude and GPT models".into()),
                                used_percent: 6.0,
                                window_minutes: Some(300),
                                resets_at_ms: Some(now + 4 * 3_600_000),
                                as_of_ms: Some(now - 90_000),
                            },
                            LimitWindow {
                                name: "Weekly".into(),
                                scope: Some("Claude and GPT models".into()),
                                used_percent: 18.0,
                                window_minutes: Some(10080),
                                resets_at_ms: Some(now + 6 * 86_400_000),
                                as_of_ms: Some(now - 90_000),
                            },
                        ],
                    },
                ],
            },
            codex: CodexUsage {
                plan: Some("pro".into()),
                credits_balance: None,
                credits_unlimited: true,
                limits: vec![
                    LimitWindow {
                        name: "5-hour".into(),
                        scope: None,
                        used_percent: 22.0,
                        window_minutes: Some(300),
                        resets_at_ms: Some(now + 3 * 3_600_000),
                        as_of_ms: Some(now - 240_000),
                    },
                    LimitWindow {
                        name: "weekly".into(),
                        scope: None,
                        used_percent: 38.0,
                        window_minutes: Some(10080),
                        resets_at_ms: Some(now + 4 * 86_400_000),
                        as_of_ms: Some(now - 240_000),
                    },
                ],
            },
            omp_accounts: vec![OmpAccount {
                provider: "anthropic".into(),
                label: "Claude".into(),
                plan: Some("max".into()),
                as_of_ms: Some(now - 180_000),
                limits: vec![LimitWindow {
                    name: "5-hour".into(),
                    scope: None,
                    used_percent: 42.0,
                    window_minutes: Some(300),
                    resets_at_ms: Some(now + 2 * 3_600_000),
                    as_of_ms: Some(now - 180_000),
                }],
            }],
            shares: vec![
                LoginShare {
                    id: "instance:ana/sandbox:garden".into(),
                    label: "Ana · garden".into(),
                    person: Some("Ana".into()),
                    sandbox: Some("garden".into()),
                    login_source: "coordinator".into(),
                    state: "active".into(),
                    requests: 38,
                    input_tokens: 410_000,
                    output_tokens: 34_000,
                    last_used_ms: Some(now - 45_000),
                    error: None,
                },
                LoginShare {
                    id: "sandbox:groceries".into(),
                    label: "groceries".into(),
                    person: None,
                    sandbox: Some("groceries".into()),
                    login_source: "own".into(),
                    state: "ready".into(),
                    requests: 12,
                    input_tokens: 150_000,
                    output_tokens: 11_000,
                    last_used_ms: Some(now - 900_000),
                    error: None,
                },
                LoginShare {
                    id: "person:milo".into(),
                    label: "Milo".into(),
                    person: Some("Milo".into()),
                    sandbox: None,
                    login_source: "own".into(),
                    state: "granted".into(),
                    requests: 0,
                    input_tokens: 0,
                    output_tokens: 0,
                    last_used_ms: None,
                    error: None,
                },
            ],
            agents: vec![
                AgentConsumer {
                    id: "a1".into(),
                    conversation_key: "c:usage".into(),
                    title: "Build usage plugin".into(),
                    provider: "claude".into(),
                    project: "vendetta".into(),
                    person: None,
                    team: Some("Master".into()),
                    state: "running".into(),
                    live: true,
                    updated_ms: now - 10_000,
                    as_of_ms: Some(now - 10_000),
                    limit_resets_ms: None,
                    model: Some("Opus 5.5".into()),
                    model_vendor: Some("Claude".into()),
                    login_source: Some("own".into()),
                    supported: true,
                    context: Some(ContextSummary {
                        used: 620_000,
                        window: Some(1_000_000),
                    }),
                    session: Some(TokenTotals {
                        input: 140_000,
                        output: 28_000,
                        cache_read: 1_240_000,
                        cache_write: 64_000,
                        reasoning: None,
                        cost_usd: Some(4.82),
                        responses: 24,
                    }),
                },
                AgentConsumer {
                    id: "a2".into(),
                    conversation_key: "c:codex".into(),
                    title: "Fix HUD resize".into(),
                    provider: "codex".into(),
                    project: "vendetta".into(),
                    person: None,
                    team: None,
                    state: "idle".into(),
                    live: true,
                    updated_ms: now - 120_000,
                    as_of_ms: Some(now - 120_000),
                    limit_resets_ms: None,
                    model: Some("GPT-5.5 Codex".into()),
                    model_vendor: Some("OpenAI".into()),
                    login_source: Some("own".into()),
                    supported: true,
                    context: Some(ContextSummary {
                        used: 176_000,
                        window: Some(200_000),
                    }),
                    session: Some(TokenTotals {
                        input: 180_000,
                        output: 19_000,
                        cache_read: 420_000,
                        cache_write: 0,
                        reasoning: Some(8_000),
                        cost_usd: None,
                        responses: 11,
                    }),
                },
                AgentConsumer {
                    id: "a3".into(),
                    conversation_key: "c:agy".into(),
                    title: "Billing reconciliation".into(),
                    provider: "agy".into(),
                    project: "billing".into(),
                    person: None,
                    team: None,
                    state: "exited".into(),
                    live: false,
                    updated_ms: now - 1_800_000,
                    as_of_ms: Some(now - 1_800_000),
                    limit_resets_ms: None,
                    model: Some("gemini-4-hydrogen-high".into()),
                    model_vendor: Some("Gemini".into()),
                    login_source: None,
                    supported: true,
                    context: Some(ContextSummary {
                        used: 92_000,
                        window: None,
                    }),
                    session: Some(TokenTotals {
                        input: 82_000,
                        output: 9_400,
                        cache_read: 180_000,
                        cache_write: 0,
                        reasoning: None,
                        cost_usd: None,
                        responses: 7,
                    }),
                },
            ],
        }
    }

    #[test]
    fn builds_page_with_all_providers_shares_and_grouped_consumers() {
        let snap = sample_snapshot();
        let page = build(&snap, snap.as_of_ms);
        assert_eq!(page["page"], "usage");
        assert_eq!(page["title"], "Usage");
        assert!(page["nodes"]["sec:claude"].is_object());
        assert!(page["nodes"]["sec:agy"].is_object());
        assert!(page["nodes"]["sec:codex"].is_object());
        assert!(page["nodes"]["sec:omp"].is_object());
        assert!(page["nodes"]["sec:shares"].is_object());
        assert!(page["nodes"]["sec:consumers"].is_object());
        // Coordinator 5-hour at 84% creates a warning notice.
        let notices = page["nodes"]["notices"]["children"].as_array().unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(page["nodes"][notices[0].as_str().unwrap()]["tone"], "ask");
        // Nav contribution carries peak 84% in ask tone.
        let mut nav = Nav::default();
        let entry = nav.next(&snap, Instant::now()).unwrap();
        assert_eq!(entry["status"]["text"], "84%");
        assert_eq!(entry["status"]["tone"], "ask");
        // Small wobble does not republish nav immediately.
        let mut minor = snap.clone();
        minor.claude_accounts[1].limits[0].used_percent = 85.0;
        assert!(nav.next(&minor, Instant::now()).is_none());
    }

    #[test]
    fn writes_or_checks_fixtures() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tests/fixtures");
        let snap = sample_snapshot();
        let page = build(&snap, snap.as_of_ms);
        let empty = build(
            &UsageSnapshot {
                as_of_ms: snap.as_of_ms,
                ..UsageSnapshot::default()
            },
            snap.as_of_ms,
        );
        let mut nav = Nav::default();
        let nav_entry = nav.next(&snap, Instant::now()).unwrap();

        let files = [
            ("usage-page.json", page),
            ("usage-page-empty.json", empty),
            ("usage-nav.json", nav_entry),
        ];
        if std::env::var_os("VENDETTA_WRITE_FIXTURES").is_some() {
            for (name, value) in &files {
                std::fs::write(
                    root.join(name),
                    serde_json::to_string_pretty(value).unwrap() + "\n",
                )
                .unwrap();
            }
        } else {
            for (name, value) in &files {
                let path = root.join(name);
                assert!(
                    path.exists(),
                    "{name} missing: run VENDETTA_WRITE_FIXTURES=1 cargo test -p vendetta-usage"
                );
                let disk: Value =
                    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                assert_eq!(
                    &disk, value,
                    "{name} is stale: run VENDETTA_WRITE_FIXTURES=1 cargo test -p vendetta-usage"
                );
            }
        }
    }
}
