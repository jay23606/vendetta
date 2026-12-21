//! Unit tests for usage collection, cache parsing, and login grouping.

use super::accounts::{AccountReading, same_account};
use super::caches::{parse_claude_json, parse_limits, read_omp_limits};
use super::*;
use crate::model::ClaudeAccount;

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
