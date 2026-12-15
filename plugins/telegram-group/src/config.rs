//! Configuration and validation for `[plugins.telegram-group]`.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use vendetta_credentials::TokenSource;

fn default_auto_resume() -> bool {
    true
}

/// Who in a bound Telegram group may address the agent.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum GroupMembers {
    /// Only Telegram user IDs in the group's effective `allowed_user_ids` whitelist.
    #[default]
    Listed,
    /// Any human user in the bound group (bots are still rejected).
    Everyone,
}

/// Telegram group bridge settings under `[plugins.telegram-group]`.
#[derive(Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The bot's token: from an environment variable, a command, or the password
    /// manager.
    pub token: TokenSource,
    /// Default member access mode for bound groups (`"listed"` or `"everyone"`).
    #[serde(default)]
    pub members: GroupMembers,
    /// Default Telegram user IDs allowed to address agents in bound groups.
    #[serde(default)]
    pub allowed_user_ids: Vec<i64>,
    /// Group-to-agent bindings configured in `config.toml`.
    #[serde(default)]
    pub groups: Vec<GroupBinding>,
    /// Read by the core's supervisor.
    #[serde(default, rename = "enabled")]
    #[schemars(skip)]
    _enabled: serde::de::IgnoredAny,
}

/// One 1:1 binding between a Telegram group chat and a Vendetta agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupBinding {
    /// Telegram group or supergroup chat ID (negative integer).
    pub chat_id: i64,
    /// Optional project filter (name, id, path, or directory basename).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Regular expression matched against the agent's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Exact agent identifier (`conversation_key`, `process_key`, `session_id`, `id`, or `declared.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Per-group member access mode (`"listed"` or `"everyone"`); inherits `members` when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<GroupMembers>,
    /// Per-group allowed Telegram user IDs; overrides `allowed_user_ids` when non-empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_user_ids: Vec<i64>,
    /// Automatically resume an exited or idle-stopped matching conversation on message.
    #[serde(default = "default_auto_resume")]
    pub auto_resume: bool,
    /// Optional prompt label shown in the agent's chat (1..=40 chars, single line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Validates the plugin's TOML settings and every configured group binding.
pub fn validate(settings: &Settings) -> Result<()> {
    settings.token.validate()?;
    for &user_id in &settings.allowed_user_ids {
        ensure!(
            user_id > 0,
            "plugins.telegram-group.allowed_user_ids entries must be positive"
        );
    }
    let mut seen_chats = HashSet::with_capacity(settings.groups.len());
    let mut seen_ids = HashSet::with_capacity(settings.groups.len());
    for group in &settings.groups {
        validate_binding(group)?;
        ensure!(
            seen_chats.insert(group.chat_id),
            "Duplicate Telegram group chat_id {}",
            group.chat_id
        );
        if let Some(id) = group.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            ensure!(seen_ids.insert(id), "Duplicate Telegram group id {id}");
        }
    }
    Ok(())
}

/// Validates a single [`GroupBinding`] (used for both TOML and UI-managed bindings).
pub(crate) fn validate_binding(binding: &GroupBinding) -> Result<()> {
    ensure!(
        binding.chat_id < 0,
        "Telegram group chat_id {} must be negative",
        binding.chat_id
    );
    for &user_id in &binding.allowed_user_ids {
        ensure!(
            user_id > 0,
            "Telegram group {} allowed_user_ids entries must be positive",
            binding.chat_id
        );
    }
    if let Some(project) = &binding.project {
        ensure!(
            !project.trim().is_empty(),
            "Group binding project filter must not be blank"
        );
    }
    if let Some(title) = &binding.title {
        ensure!(
            !title.trim().is_empty(),
            "Group binding title regex must not be blank"
        );
        regex::Regex::new(title)
            .with_context(|| format!("Invalid group binding title regex: {title}"))?;
    }
    if let Some(id) = &binding.id {
        ensure!(!id.trim().is_empty(), "Group binding id must not be blank");
    }
    ensure!(
        binding.title.is_some() || binding.id.is_some(),
        "Group binding {} must set at least one of title or id",
        binding.chat_id
    );
    if let Some(label) = &binding.label {
        validate_label(label)?;
    }
    Ok(())
}

/// Validates a prompt label (`1..=40` characters after trimming, single line).
pub(crate) fn validate_label(label: &str) -> Result<()> {
    let trimmed = label.trim();
    let count = trimmed.chars().count();
    ensure!(
        (1..=40).contains(&count) && !label.chars().any(char::is_control),
        "Group binding label must be 1 to 40 characters on a single line"
    );
    Ok(())
}

/// Returns the effective member access mode for `binding`.
pub(crate) fn effective_members(
    binding: &GroupBinding,
    default_members: GroupMembers,
) -> GroupMembers {
    binding.members.unwrap_or(default_members)
}

/// Returns the effective user ID whitelist for `binding`.
pub(crate) fn effective_whitelist<'a>(binding: &'a GroupBinding, defaults: &'a [i64]) -> &'a [i64] {
    if binding.allowed_user_ids.is_empty() {
        defaults
    } else {
        &binding.allowed_user_ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PLUGIN;
    use vendetta_ui_common::plugin::parse_plugin_table;

    fn sample_toml() -> &'static str {
        r#"
[plugins.telegram-group]
enabled = true
token = { env = "TG_GROUP_TOKEN" }
allowed_user_ids = [101, 202]

[[plugins.telegram-group.groups]]
chat_id = -1001234567890
project = "vendetta"
title = "^backend-.*"
"#
    }

    #[test]
    fn settings_schema_is_current() {
        vendetta_protocol::plugin_settings::check_settings_schema::<Settings>(
            PLUGIN,
            env!("CARGO_MANIFEST_DIR"),
        );
    }

    #[test]
    fn valid_settings_and_core_fields_parse_and_validate() {
        let table = parse_plugin_table::<Settings>(
            &format!(
                "view = \"agents\"\n[plugins.telegram-group]\ncommand = [\"vendetta-telegram-group\"]\n{}",
                sample_toml().trim_start().trim_start_matches("[plugins.telegram-group]\n")
            ),
            PLUGIN,
        )
        .unwrap();
        let settings = table.settings.unwrap();
        validate(&settings).unwrap();
        assert_eq!(settings.allowed_user_ids, [101, 202]);
        assert_eq!(settings.groups.len(), 1);
        assert!(settings.groups[0].auto_resume);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let raw = format!("{}\nextra_field = 123\n", sample_toml());
        assert!(parse_plugin_table::<Settings>(&raw, PLUGIN).is_err());
    }

    #[test]
    fn validate_rejects_invalid_chat_ids_users_regex_and_duplicates() {
        let base = parse_plugin_table::<Settings>(sample_toml(), PLUGIN)
            .unwrap()
            .settings
            .unwrap();

        // Non-negative chat_id
        let mut s = base.clone();
        s.groups[0].chat_id = 123;
        assert!(validate(&s).is_err());
        s.groups[0].chat_id = 0;
        assert!(validate(&s).is_err());

        // Duplicate chat_id
        let mut s = base.clone();
        s.groups.push(s.groups[0].clone());
        assert!(validate(&s).is_err());

        // Duplicate non-empty id
        let mut s = base.clone();
        s.groups[0].title = None;
        s.groups[0].id = Some("conv-dup".into());
        let mut second = s.groups[0].clone();
        second.chat_id = -1009999999999;
        s.groups.push(second);
        assert!(validate(&s).is_err());

        // Zero or negative allowed_user_ids
        let mut s = base.clone();
        s.allowed_user_ids = vec![0];
        assert!(validate(&s).is_err());
        let mut s = base.clone();
        s.groups[0].allowed_user_ids = vec![-5];
        assert!(validate(&s).is_err());

        // Missing both title and id
        let mut s = base.clone();
        s.groups[0].title = None;
        s.groups[0].id = None;
        assert!(validate(&s).is_err());

        // Invalid regex in title
        let mut s = base.clone();
        s.groups[0].title = Some("[unclosed".into());
        assert!(validate(&s).is_err());

        // Invalid label (too long or multiline)
        let mut s = base.clone();
        s.groups[0].label = Some("a".repeat(41));
        assert!(validate(&s).is_err());
        s.groups[0].label = Some("line1\nline2".into());
        assert!(validate(&s).is_err());

        // Valid id-only binding with label
        let mut s = base;
        s.groups[0].title = None;
        s.groups[0].id = Some("vendetta:conversation:v1/5:codex/3:abc".into());
        s.groups[0].label = Some("ops-group".into());
        validate(&s).unwrap();
    }

    #[test]
    fn members_defaults_to_listed_and_supports_per_group_override() {
        let base = parse_plugin_table::<Settings>(sample_toml(), PLUGIN)
            .unwrap()
            .settings
            .unwrap();
        assert_eq!(base.members, GroupMembers::Listed);
        assert_eq!(base.groups[0].members, None);
        assert_eq!(
            effective_members(&base.groups[0], base.members),
            GroupMembers::Listed
        );

        let raw = r#"
[plugins.telegram-group]
token = { env = "TG_GROUP_TOKEN" }
members = "everyone"

[[plugins.telegram-group.groups]]
chat_id = -1001
title = "^open$"

[[plugins.telegram-group.groups]]
chat_id = -1002
title = "^restricted$"
members = "listed"
allowed_user_ids = [101]
"#;
        let s = parse_plugin_table::<Settings>(raw, PLUGIN)
            .unwrap()
            .settings
            .unwrap();
        validate(&s).unwrap();
        assert_eq!(s.members, GroupMembers::Everyone);
        assert_eq!(
            effective_members(&s.groups[0], s.members),
            GroupMembers::Everyone
        );
        assert_eq!(
            effective_members(&s.groups[1], s.members),
            GroupMembers::Listed
        );
    }
}
