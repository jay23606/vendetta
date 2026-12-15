//! Plugin UI builder and `ui_call` / `ui_wanted` handlers for `telegram-group`.
//!
//! Publishes:
//! - `settings` slot contribution -> `"settings"` page
//! - `chat_menu` slot contribution -> `"chat-<slug>"` on-demand pages

use crate::{
    config::{
        GroupBinding, GroupMembers, Settings, effective_members, effective_whitelist,
        validate_binding, validate_label,
    },
    resolve::{BindingStatus, Resolution, resolve_all_bindings, resolve_binding},
    state::{StateStore, UiBinding},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use vendetta_protocol::{AgentInfo, Client, rpc::agents::HistoryListing};
use vendetta_telegram_bot::api::BotIdentity;

const SETTINGS_PAGE: &str = "settings";
const CHAT_PAGE_PREFIX: &str = "chat-";
const MAX_ON_DEMAND_PAGES: usize = 32;
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const FIELD_MAX: usize = 2000;

/// Tracks published UI state so pages are only republished when their JSON changes.
pub struct UiManager {
    contributions_sent: bool,
    last_settings_json: Option<String>,
    /// `page_id` -> `conversation_key`
    chat_pages: HashMap<String, String>,
    chat_page_order: VecDeque<String>,
    last_chat_json: HashMap<String, String>,
}

impl Default for UiManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Snapshot passed to [`UiManager::sync_pages`].
pub struct UiContext<'a> {
    pub bot: Option<&'a BotIdentity>,
    pub bot_error: Option<&'a str>,
    pub settings: &'a Settings,
    pub ui_bindings: &'a [UiBinding],
    pub agents: &'a [AgentInfo],
    pub history: &'a [HistoryListing],
}

impl UiManager {
    pub fn new() -> Self {
        Self {
            contributions_sent: false,
            last_settings_json: None,
            chat_pages: HashMap::new(),
            chat_page_order: VecDeque::new(),
            last_chat_json: HashMap::new(),
        }
    }

    /// Publishes contributions once and refreshes `settings` and any open
    /// on-demand `chat-*` pages whenever their serialized JSON changes.
    pub fn sync_pages(&mut self, client: &Client, ctx: &UiContext<'_>) -> Result<()> {
        let settings_page = build_settings_page(
            ctx.bot,
            ctx.bot_error,
            ctx.settings,
            ctx.ui_bindings,
            ctx.agents,
            ctx.history,
        );
        self.publish_page_if_changed(client, SETTINGS_PAGE, &settings_page)?;

        if !self.contributions_sent {
            client.call_timeout(
                "ui_set_contributions",
                contributions_payload(),
                CALL_TIMEOUT,
            )?;
            self.contributions_sent = true;
        }

        let open_pages: Vec<(String, String)> = self
            .chat_pages
            .iter()
            .map(|(page, key)| (page.clone(), key.clone()))
            .collect();
        for (page_id, conversation_key) in open_pages {
            let built = build_chat_page(
                &page_id,
                &conversation_key,
                ctx.settings,
                ctx.ui_bindings,
                ctx.agents,
                ctx.history,
            );
            self.publish_chat_page_if_changed(client, &page_id, &built)?;
        }
        Ok(())
    }

    /// Handles `Event::UiWanted { page }` for an on-demand `chat-<slug>` page.
    pub fn handle_wanted(
        &mut self,
        client: &Client,
        page_id: &str,
        settings: &Settings,
        ui_bindings: &[UiBinding],
        agents: &[AgentInfo],
        history: &[HistoryListing],
    ) -> Result<()> {
        let Some(slug) = page_id.strip_prefix(CHAT_PAGE_PREFIX) else {
            return Ok(());
        };
        let key = self
            .chat_pages
            .get(page_id)
            .cloned()
            .or_else(|| find_key_for_slug(slug, ui_bindings, settings, agents, history));
        let Some(conversation_key) = key else {
            return Ok(());
        };
        self.remember_chat_page(client, page_id, &conversation_key)?;
        let built = build_chat_page(
            page_id,
            &conversation_key,
            settings,
            ui_bindings,
            agents,
            history,
        );
        self.publish_chat_page_if_changed(client, page_id, &built)
    }

    /// Handles `Event::UiCall { call }` using `ui_take` and `ui_reply`.
    /// Returns `true` when `state.ui_bindings` changed.
    pub fn handle_call(
        &mut self,
        client: &Client,
        call: u64,
        settings: &Settings,
        state: &mut StateStore,
        agents: &[AgentInfo],
        history: &[HistoryListing],
    ) -> Result<bool> {
        let taken = client.call_timeout("ui_take", json!({"call": call}), CALL_TIMEOUT)?;
        let action = taken["action"].as_str().unwrap_or_default().to_owned();
        let outcome =
            self.dispatch_action(client, &action, &taken, settings, state, agents, history);
        let changed = matches!(outcome, Ok((_, true)));
        let reply = match outcome {
            Ok((result, _)) => json!({"call": call, "result": result}),
            Err(error) => json!({"call": call, "error": format!("{error:#}")}),
        };
        client.call_timeout("ui_reply", reply, CALL_TIMEOUT)?;
        Ok(changed)
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_action(
        &mut self,
        client: &Client,
        action: &str,
        taken: &Value,
        settings: &Settings,
        state: &mut StateStore,
        agents: &[AgentInfo],
        history: &[HistoryListing],
    ) -> Result<(Value, bool)> {
        if action == "chat_share" {
            let key = taken["context"]["conversation_key"]
                .as_str()
                .filter(|k| !k.is_empty())
                .context("Open Telegram group sharing from a chat")?;
            let page_id = chat_page_id(key);
            self.remember_chat_page(client, &page_id, key)?;
            let built = build_chat_page(
                &page_id,
                key,
                settings,
                &state.data.ui_bindings,
                agents,
                history,
            );
            self.publish_chat_page_if_changed(client, &page_id, &built)?;
            return Ok((json!({"on": {"page": page_id}}), false));
        }

        ensure!(
            taken["caller"]["owner"].as_bool() == Some(true),
            "Only the owner can change Telegram group bindings"
        );

        let result = apply_mutation(
            action,
            taken,
            settings,
            &mut state.data.ui_bindings,
            agents,
            history,
        )?;
        state.save_if_changed()?;
        Ok((result, true))
    }

    fn remember_chat_page(&mut self, client: &Client, page_id: &str, key: &str) -> Result<()> {
        if !self.chat_pages.contains_key(page_id) {
            if self.chat_page_order.len() >= MAX_ON_DEMAND_PAGES
                && let Some(evicted) = self.chat_page_order.pop_front()
            {
                self.chat_pages.remove(&evicted);
                self.last_chat_json.remove(&evicted);
                let _ =
                    client.call_timeout("ui_remove_page", json!({"page": evicted}), CALL_TIMEOUT);
            }
            self.chat_page_order.push_back(page_id.to_owned());
        }
        self.chat_pages.insert(page_id.to_owned(), key.to_owned());
        Ok(())
    }

    fn publish_page_if_changed(
        &mut self,
        client: &Client,
        page_id: &str,
        page: &Value,
    ) -> Result<()> {
        let serialized = serde_json::to_string(page)?;
        if self.last_settings_json.as_deref() == Some(serialized.as_str()) {
            return Ok(());
        }
        client.call_timeout("ui_set_page", page.clone(), CALL_TIMEOUT)?;
        self.last_settings_json = Some(serialized);
        let _ = page_id;
        Ok(())
    }

    fn publish_chat_page_if_changed(
        &mut self,
        client: &Client,
        page_id: &str,
        page: &Value,
    ) -> Result<()> {
        let serialized = serde_json::to_string(page)?;
        if self
            .last_chat_json
            .get(page_id)
            .is_some_and(|prev| prev == &serialized)
        {
            return Ok(());
        }
        client.call_timeout("ui_set_page", page.clone(), CALL_TIMEOUT)?;
        self.last_chat_json.insert(page_id.to_owned(), serialized);
        Ok(())
    }
}

/// Applies one mutating UI action (`add_binding`, `share_chat`, `edit_whitelist`,
/// `remove_binding`) against `settings` and `ui_bindings`.
pub(crate) fn apply_mutation(
    action: &str,
    taken: &Value,
    settings: &Settings,
    ui_bindings: &mut Vec<UiBinding>,
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> Result<Value> {
    let fields = &taken["context"]["fields"];
    let args = &taken["args"];
    match action {
        "add_binding" => {
            let chat_id = parse_chat_id(fields["chat_id"].as_str().unwrap_or_default())?;
            ensure_chat_unbound(chat_id, settings, ui_bindings)?;
            let project = parse_optional_trimmed(fields["project"].as_str());
            let target = fields["target"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Enter a target title regex or agent ID")?;
            let (title, id) = parse_target_spec(target)?;
            let allowed_user_ids =
                parse_user_ids(fields["allowed_user_ids"].as_str().unwrap_or_default())?;
            let binding = UiBinding {
                chat_id,
                project,
                title,
                id,
                members: None,
                allowed_user_ids,
                auto_resume: true,
                label: None,
            };
            validate_binding(&binding)?;
            ensure_target_unbound(&binding, None, settings, ui_bindings, agents, history)?;
            ui_bindings.push(binding);
            Ok(json!({"notice": format!("Bound Telegram group {chat_id}")}))
        }
        "share_chat" => {
            let conversation_key = args["conversation_key"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .context("Missing conversation_key")?;
            let chat_id = parse_chat_id(fields["chat_id"].as_str().unwrap_or_default())?;
            ensure_chat_unbound(chat_id, settings, ui_bindings)?;
            let allowed_user_ids =
                parse_user_ids(fields["allowed_user_ids"].as_str().unwrap_or_default())?;
            let members = parse_members_toggle(fields, settings.members);
            let label = parse_optional_trimmed(fields["label"].as_str());
            if let Some(ref lbl) = label {
                validate_label(lbl)?;
            }
            let binding = UiBinding {
                chat_id,
                project: None,
                title: None,
                id: Some(conversation_key.to_owned()),
                members,
                allowed_user_ids,
                auto_resume: true,
                label,
            };
            validate_binding(&binding)?;
            ensure_target_unbound(
                &binding,
                Some(conversation_key),
                settings,
                ui_bindings,
                agents,
                history,
            )?;
            ui_bindings.push(binding);
            Ok(json!({"notice": format!("Shared conversation in Telegram group {chat_id}")}))
        }
        "edit_whitelist" => {
            let chat_id = args["chat_id"].as_i64().context("Missing chat_id")?;
            let binding = ui_bindings
                .iter_mut()
                .find(|b| b.chat_id == chat_id)
                .context("UI binding not found")?;
            let allowed_user_ids =
                parse_user_ids(fields["allowed_user_ids"].as_str().unwrap_or_default())?;
            binding.allowed_user_ids = allowed_user_ids;
            if fields
                .get("allow_everyone")
                .and_then(Value::as_str)
                .is_some()
            {
                binding.members = parse_members_toggle(fields, settings.members);
            }
            validate_binding(binding)?;
            Ok(json!({"notice": format!("Updated whitelist for group {chat_id}")}))
        }
        "remove_binding" => {
            let chat_id = args["chat_id"].as_i64().context("Missing chat_id")?;
            let before = ui_bindings.len();
            ui_bindings.retain(|b| b.chat_id != chat_id);
            ensure!(ui_bindings.len() < before, "UI binding not found");
            Ok(json!({"notice": format!("Removed binding for group {chat_id}")}))
        }
        other => bail!("Unknown action {other}"),
    }
}

fn ensure_chat_unbound(chat_id: i64, settings: &Settings, ui_bindings: &[UiBinding]) -> Result<()> {
    let bound = settings.groups.iter().any(|g| g.chat_id == chat_id)
        || ui_bindings.iter().any(|b| b.chat_id == chat_id);
    ensure!(!bound, "This Telegram group is already bound");
    Ok(())
}

fn ensure_target_unbound(
    candidate: &GroupBinding,
    explicit_conversation_key: Option<&str>,
    settings: &Settings,
    ui_bindings: &[UiBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> Result<()> {
    let existing: Vec<&GroupBinding> = settings.groups.iter().chain(ui_bindings.iter()).collect();
    if let Some(new_id) = candidate
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let dup_id = existing.iter().any(|b| {
            b.id.as_deref()
                .map(str::trim)
                .is_some_and(|id| id == new_id)
        });
        ensure!(
            !dup_id,
            "This agent ID is already bound to another Telegram group"
        );
    }

    let mut target_keys: Vec<String> = Vec::new();
    if let Some(key) = explicit_conversation_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        target_keys.push(key.to_owned());
    }
    if let Ok(Resolution::Exact(target)) = resolve_binding(candidate, agents, history) {
        let key = target.conversation_key();
        if !key.is_empty() && !target_keys.iter().any(|k| k == key) {
            target_keys.push(key.to_owned());
        }
    }

    for key in &target_keys {
        for other in &existing {
            if other
                .id
                .as_deref()
                .map(str::trim)
                .is_some_and(|id| id == key)
            {
                bail!("This conversation is already bound to another Telegram group");
            }
            if let Ok(Resolution::Exact(target)) = resolve_binding(other, agents, history)
                && target.conversation_key() == key
            {
                bail!("This conversation is already bound to another Telegram group");
            }
        }
    }
    Ok(())
}

fn parse_chat_id(raw: &str) -> Result<i64> {
    let chat_id: i64 = raw
        .trim()
        .parse()
        .context("Group chat_id must be a negative integer")?;
    ensure!(chat_id < 0, "Telegram group chat_id must be negative");
    Ok(chat_id)
}

fn parse_user_ids(raw: &str) -> Result<Vec<i64>> {
    let mut ids = Vec::new();
    for part in raw.split(|c: char| c == ',' || c.is_whitespace()) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let id: i64 = part
            .parse()
            .with_context(|| format!("Invalid Telegram user ID: {part}"))?;
        ensure!(id > 0, "Telegram user IDs must be positive integers");
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn parse_optional_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_target_spec(target: &str) -> Result<(Option<String>, Option<String>)> {
    if let Some(id) = target.strip_prefix("id:") {
        let id = id.trim();
        ensure!(!id.is_empty(), "Target agent ID must not be empty");
        return Ok((None, Some(id.to_owned())));
    }
    if target.starts_with("vendetta:") {
        return Ok((None, Some(target.to_owned())));
    }
    regex::Regex::new(target)
        .with_context(|| format!("Invalid title regular expression: {target}"))?;
    Ok((Some(target.to_owned()), None))
}

/// Deterministic `chat-<slug>` page ID for a `conversation_key`.
pub fn chat_page_id(conversation_key: &str) -> String {
    format!("{CHAT_PAGE_PREFIX}{}", short_key(conversation_key))
}

fn short_key(key: &str) -> String {
    // FNV-1a 64-bit hash formatted as 16 lowercase hex chars matching `word()`.
    let h1 = fnv1a_64(key.as_bytes(), 0xcbf2_9ce4_8422_2325);
    format!("{h1:016x}")
}

fn fnv1a_64(bytes: &[u8], seed: u64) -> u64 {
    let mut hash = seed;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn find_key_for_slug(
    slug: &str,
    ui_bindings: &[UiBinding],
    settings: &Settings,
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> Option<String> {
    agents
        .iter()
        .map(|a| a.conversation_key.as_str())
        .chain(history.iter().map(|h| h.conversation_key.as_str()))
        .chain(
            settings
                .groups
                .iter()
                .chain(ui_bindings.iter())
                .filter_map(|b| b.id.as_deref()),
        )
        .find(|key| !key.is_empty() && short_key(key) == slug)
        .map(str::to_owned)
}

pub fn contributions_payload() -> Value {
    json!({
        "contributions": [
            {
                "id": "settings",
                "slot": "settings",
                "label": "Telegram group",
                "icon": {"symbol": "team"},
                "on": {"page": SETTINGS_PAGE},
            },
            {
                "id": "chat_share",
                "slot": "chat_menu",
                "label": "Telegram group",
                "icon": {"symbol": "team"},
                "on": {"action": "chat_share"},
            }
        ],
        "on_demand": [CHAT_PAGE_PREFIX],
    })
}

/// Builds the `settings` slot page (`docs/dev/plugin-ui-settings.md` compliant).
pub fn build_settings_page(
    bot: Option<&BotIdentity>,
    bot_error: Option<&str>,
    settings: &Settings,
    ui_bindings: &[UiBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> Value {
    let mut nodes: BTreeMap<String, Value> = BTreeMap::new();
    let mut top_children: Vec<String> = Vec::new();

    let all: Vec<&GroupBinding> = settings.groups.iter().chain(ui_bindings.iter()).collect();
    let resolved = resolve_all_bindings(&all, agents, history);
    let toml_statuses = &resolved.per_binding[..settings.groups.len()];
    let ui_statuses = &resolved.per_binding[settings.groups.len()..];
    let has_conflict = !resolved.conflicted_chats.is_empty()
        || !resolved.conflicted_keys.is_empty()
        || resolved
            .per_binding
            .iter()
            .any(|s| matches!(s, BindingStatus::Conflicted(_)));

    let bot_summary = match (bot, bot_error) {
        (Some(id), None) => match &id.username {
            Some(name) => format!("Bot @{name}"),
            None => format!("Bot {}", id.id),
        },
        (_, Some(_)) => "Bot error".to_owned(),
        (None, None) => "Bot connecting…".to_owned(),
    };
    let subtitle = format!(
        "{bot_summary} · {} TOML, {} UI bindings",
        settings.groups.len(),
        ui_bindings.len()
    );
    nodes.insert(
        "head".into(),
        json!({"kind": "header", "title": "Telegram group", "subtitle": clip_line(&subtitle, 120)}),
    );
    top_children.push("head".into());

    let mut status_children: Vec<String> = Vec::new();
    if let Some(error) = bot_error {
        nodes.insert(
            "bot-error".into(),
            json!({
                "kind": "notice",
                "kicker": "Bot connection",
                "text": clip_line(error, 200),
                "tone": "alarm",
                "on": {"page": SETTINGS_PAGE},
            }),
        );
        status_children.push("bot-error".into());
    }
    if has_conflict {
        nodes.insert(
            "conflict-notice".into(),
            json!({
                "kind": "notice",
                "kicker": "Binding conflict",
                "text": "Two or more bindings clash on a group chat_id or target the same conversation. Prompts and replies are paused for conflicted bindings.",
                "tone": "alarm",
                "on": {"page": SETTINGS_PAGE},
            }),
        );
        status_children.push("conflict-notice".into());
    }
    if !status_children.is_empty() {
        nodes.insert(
            "status-section".into(),
            json!({"kind": "section", "title": "Attention", "children": status_children}),
        );
        top_children.push("status-section".into());
    }

    // Read-only TOML bindings section.
    let mut toml_children: Vec<String> = Vec::new();
    if settings.groups.is_empty() {
        nodes.insert(
            "toml-empty".into(),
            json!({
                "kind": "empty",
                "title": "No groups in config.toml",
                "text": "Add [[plugins.telegram-group.groups]] or bind a group below."
            }),
        );
        toml_children.push("toml-empty".into());
    } else {
        let mut list_children = Vec::new();
        for (idx, (binding, status)) in settings.groups.iter().zip(toml_statuses).enumerate() {
            let key = format!("toml-row-{idx}");
            nodes.insert(
                key.clone(),
                binding_row(binding, status, settings, "config.toml"),
            );
            list_children.push(key);
        }
        nodes.insert(
            "toml-list".into(),
            json!({"kind": "list", "children": list_children}),
        );
        toml_children.push("toml-list".into());
    }
    nodes.insert(
        "toml-section".into(),
        json!({"kind": "section", "title": "Configured in config.toml", "children": toml_children}),
    );
    top_children.push("toml-section".into());

    // UI-managed bindings section.
    let mut ui_children: Vec<String> = Vec::new();
    let default_uids = format_user_ids(&settings.allowed_user_ids);
    let add_fields = vec![
        json!({"id": "chat_id", "label": "Group chat ID", "placeholder": "-1001234567890"}),
        json!({"id": "project", "label": "Project (optional)", "placeholder": "vendetta"}),
        json!({"id": "target", "label": "Title regex or agent ID", "placeholder": "my-agent"}),
        user_ids_field(&settings.allowed_user_ids, &default_uids),
    ];

    nodes.insert(
        "add-binding".into(),
        json!({
            "kind": "button",
            "label": "Add group binding",
            "style": "primary",
            "on": {"action": "add_binding"},
            "ask": {
                "title": "Add group binding",
                "text": "Bind a negative Telegram group chat_id to one Vendetta agent.",
                "fields": add_fields,
                "choices": [
                    {"label": "Bind group", "style": "primary", "on": {"action": "add_binding"}}
                ]
            }
        }),
    );
    ui_children.push("add-binding".into());

    if ui_bindings.is_empty() {
        nodes.insert(
            "ui-empty".into(),
            json!({
                "kind": "empty",
                "title": "No app bindings yet",
                "text": "Bind a group here or from a chat's Telegram group menu."
            }),
        );
        ui_children.push("ui-empty".into());
    } else {
        let mut list_children = Vec::with_capacity(ui_bindings.len());
        for (idx, (binding, status)) in ui_bindings.iter().zip(ui_statuses).enumerate() {
            let row_key = format!("ui-row-{idx}");
            let mut row = binding_row(binding, status, settings, "App binding");
            let edit_field = user_ids_field(&binding.allowed_user_ids, &default_uids);
            let everyone_field = allow_everyone_field(
                effective_members(binding, settings.members) == GroupMembers::Everyone,
            );
            row["actions"] = json!([
                {
                    "label": "Edit whitelist",
                    "on": {"action": "edit_whitelist", "args": {"chat_id": binding.chat_id}},
                    "ask": {
                        "title": format!("Whitelist for group {}", binding.chat_id),
                        "text": "Comma-separated positive Telegram user IDs (leave blank to use defaults), or allow everyone in the group.",
                        "fields": [edit_field, everyone_field],
                        "choices": [
                            {
                                "label": "Save whitelist",
                                "style": "primary",
                                "on": {"action": "edit_whitelist", "args": {"chat_id": binding.chat_id}}
                            }
                        ]
                    }
                },
                {
                    "label": "Remove",
                    "on": {"action": "remove_binding", "args": {"chat_id": binding.chat_id}},
                    "ask": {
                        "title": format!("Remove group {}?", binding.chat_id),
                        "text": format!("Remove Telegram group binding {}?", binding.chat_id),
                        "choices": [
                            {
                                "label": "Remove",
                                "style": "destructive",
                                "on": {"action": "remove_binding", "args": {"chat_id": binding.chat_id}}
                            }
                        ]
                    }
                }
            ]);
            nodes.insert(row_key.clone(), row);
            list_children.push(row_key);
        }
        nodes.insert(
            "ui-list".into(),
            json!({"kind": "list", "children": list_children}),
        );
        ui_children.push("ui-list".into());
    }
    nodes.insert(
        "ui-section".into(),
        json!({
            "kind": "section",
            "title": "App bindings",
            "subtitle": "Local to this worker; use config.toml for shared fleet setups.",
            "children": ui_children
        }),
    );
    top_children.push("ui-section".into());

    nodes.insert(
        "top".into(),
        json!({"kind": "stack", "axis": "column", "children": top_children}),
    );

    json!({
        "version": 1,
        "page": SETTINGS_PAGE,
        "title": "Telegram group",
        "root": "top",
        "nodes": nodes,
    })
}

/// Builds the on-demand `chat-<slug>` page for `conversation_key`.
pub fn build_chat_page(
    page_id: &str,
    conversation_key: &str,
    settings: &Settings,
    ui_bindings: &[UiBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> Value {
    let mut nodes: BTreeMap<String, Value> = BTreeMap::new();
    let mut top_children: Vec<String> = Vec::new();

    let all: Vec<&GroupBinding> = settings.groups.iter().chain(ui_bindings.iter()).collect();
    let resolved = resolve_all_bindings(&all, agents, history);
    let toml_statuses = &resolved.per_binding[..settings.groups.len()];
    let ui_statuses = &resolved.per_binding[settings.groups.len()..];

    let agent_title = agents
        .iter()
        .find(|a| a.conversation_key == conversation_key)
        .map(|a| a.title.as_str())
        .or_else(|| {
            history
                .iter()
                .find(|h| h.conversation_key == conversation_key)
                .map(|h| h.entry.title.as_str())
        })
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("Conversation");

    let matching_toml: Vec<(&GroupBinding, &BindingStatus)> = settings
        .groups
        .iter()
        .zip(toml_statuses)
        .filter(|(b, _)| binding_targets_conversation(b, conversation_key, agents, history))
        .collect();
    let matching_ui: Vec<(&UiBinding, &BindingStatus)> = ui_bindings
        .iter()
        .zip(ui_statuses)
        .filter(|(b, _)| binding_targets_conversation(b, conversation_key, agents, history))
        .collect();

    let total_matches = matching_toml.len() + matching_ui.len();
    let has_conflict = total_matches >= 2
        || resolved.conflicted_keys.contains(conversation_key)
        || matching_toml
            .iter()
            .chain(matching_ui.iter())
            .any(|(_, s)| matches!(s, BindingStatus::Conflicted(_)));

    let subtitle = if has_conflict {
        format!("Conflict: {total_matches} Telegram groups target this conversation")
    } else if total_matches == 0 {
        "Not shared to a Telegram group".to_owned()
    } else {
        let cid = matching_toml
            .first()
            .or_else(|| matching_ui.first())
            .map(|(b, _)| b.chat_id)
            .unwrap_or_default();
        format!("Shared in Telegram group {cid}")
    };

    nodes.insert(
        "head".into(),
        json!({
            "kind": "header",
            "title": clip_line(agent_title, 120),
            "subtitle": clip_line(&subtitle, 120),
        }),
    );
    top_children.push("head".into());

    if has_conflict {
        nodes.insert(
            "conflict-notice".into(),
            json!({
                "kind": "notice",
                "kicker": "Binding conflict",
                "text": "Multiple Telegram groups target this conversation. Prompts and replies are paused until only one binding remains.",
                "tone": "alarm",
                "on": {"page": page_id},
            }),
        );
        nodes.insert(
            "conflict-section".into(),
            json!({"kind": "section", "title": "Attention", "children": ["conflict-notice"]}),
        );
        top_children.push("conflict-section".into());
    }

    let default_uids = format_user_ids(&settings.allowed_user_ids);
    let mut active_children = Vec::new();

    for (idx, (binding, status)) in matching_toml.iter().enumerate() {
        let key = format!("chat-toml-{idx}");
        nodes.insert(
            key.clone(),
            binding_row(binding, status, settings, "config.toml (read-only)"),
        );
        active_children.push(key);
    }

    for (idx, (binding, status)) in matching_ui.iter().enumerate() {
        let row_key = format!("chat-ui-{idx}");
        nodes.insert(
            row_key.clone(),
            binding_row(binding, status, settings, "App binding"),
        );
        active_children.push(row_key);

        let edit_key = format!("chat-edit-{idx}");
        let edit_field = user_ids_field(&binding.allowed_user_ids, &default_uids);
        let everyone_field = allow_everyone_field(
            effective_members(binding, settings.members) == GroupMembers::Everyone,
        );
        nodes.insert(
            edit_key.clone(),
            json!({
                "kind": "button",
                "label": "Edit whitelist",
                "style": "secondary",
                "on": {"action": "edit_whitelist", "args": {"chat_id": binding.chat_id}},
                "ask": {
                    "title": format!("Whitelist for group {}", binding.chat_id),
                    "text": "Comma-separated positive Telegram user IDs (leave blank to use defaults), or allow everyone in the group.",
                    "fields": [edit_field, everyone_field],
                    "choices": [
                        {
                            "label": "Save whitelist",
                            "style": "primary",
                            "on": {"action": "edit_whitelist", "args": {"chat_id": binding.chat_id}}
                        }
                    ]
                }
            }),
        );

        let stop_key = format!("chat-stop-{idx}");
        nodes.insert(
            stop_key.clone(),
            json!({
                "kind": "button",
                "label": "Stop sharing",
                "style": "ghost",
                "on": {"action": "remove_binding", "args": {"chat_id": binding.chat_id}},
                "confirm": format!("Stop sharing this conversation in Telegram group {}?", binding.chat_id)
            }),
        );

        let bar_key = format!("chat-bar-{idx}");
        nodes.insert(
            bar_key.clone(),
            json!({"kind": "stack", "axis": "row", "children": [edit_key, stop_key]}),
        );
        active_children.push(bar_key);
    }

    if !active_children.is_empty() {
        nodes.insert(
            "active-section".into(),
            json!({"kind": "section", "title": "Bound Telegram groups", "children": active_children}),
        );
        top_children.push("active-section".into());
    }

    let uid_field = user_ids_field(&settings.allowed_user_ids, &default_uids);
    let everyone_field = allow_everyone_field(settings.members == GroupMembers::Everyone);
    let share_args = json!({"conversation_key": conversation_key});
    nodes.insert(
        "share-btn".into(),
        json!({
            "kind": "button",
            "label": "Share in Telegram group",
            "style": if total_matches == 0 { "primary" } else { "secondary" },
            "on": {"action": "share_chat", "args": share_args},
            "ask": {
                "title": "Share in Telegram group",
                "text": "Bind this conversation to a negative Telegram group chat_id.",
                "fields": [
                    {"id": "chat_id", "label": "Group chat ID", "placeholder": "-1001234567890"},
                    uid_field,
                    {"id": "label", "label": "Prompt label (optional)", "placeholder": "Telegram group"},
                    everyone_field
                ],
                "choices": [
                    {
                        "label": "Share in group",
                        "style": "primary",
                        "on": {"action": "share_chat", "args": share_args}
                    }
                ]
            }
        }),
    );
    nodes.insert(
        "share-section".into(),
        json!({"kind": "section", "title": "Share in a group", "children": ["share-btn"]}),
    );
    top_children.push("share-section".into());

    nodes.insert(
        "top".into(),
        json!({"kind": "stack", "axis": "column", "children": top_children}),
    );

    json!({
        "version": 1,
        "page": page_id,
        "title": "Telegram group",
        "root": "top",
        "nodes": nodes,
    })
}

fn allow_everyone_field(checked: bool) -> Value {
    json!({
        "id": "allow_everyone",
        "label": "Allow everyone in group (sandbox recommended)",
        "kind": "toggle",
        "value": checked,
    })
}

fn parse_members_toggle(fields: &Value, default_members: GroupMembers) -> Option<GroupMembers> {
    match fields.get("allow_everyone").and_then(Value::as_str) {
        Some("true") => Some(GroupMembers::Everyone),
        Some("false") => {
            (default_members == GroupMembers::Everyone).then_some(GroupMembers::Listed)
        }
        _ => None,
    }
}

fn user_ids_field(prefill: &[i64], default_uids: &str) -> Value {
    let placeholder = if default_uids.is_empty() {
        "123456789".to_owned()
    } else {
        clip_line(default_uids, 120)
    };
    let mut field = json!({
        "id": "allowed_user_ids",
        "label": "Allowed user IDs (comma-separated)",
        "placeholder": placeholder,
    });
    let formatted = format_user_ids(prefill);
    if !formatted.is_empty() && formatted.len() <= FIELD_MAX {
        field["value"] = json!(formatted);
    }
    field
}

fn binding_targets_conversation(
    binding: &GroupBinding,
    conversation_key: &str,
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> bool {
    if binding.id.as_deref() == Some(conversation_key) {
        return true;
    }
    matches!(
        resolve_binding(binding, agents, history),
        Ok(Resolution::Exact(target)) if target.conversation_key() == conversation_key
    )
}

fn binding_row(
    binding: &GroupBinding,
    status: &BindingStatus,
    settings: &Settings,
    source: &str,
) -> Value {
    let (status_text, tone) = match status {
        BindingStatus::Exact(target) => {
            let label = if target.title().trim().is_empty() {
                target.conversation_key()
            } else {
                target.title()
            };
            let tone = if target.is_live() { "ok" } else { "ask" };
            (format!("{} · {label}", target.state_summary()), tone)
        }
        BindingStatus::Ambiguous(n) => (format!("Ambiguous ({n} matches)"), "alarm"),
        BindingStatus::Conflicted(reason) => (reason.clone(), "alarm"),
        BindingStatus::None => ("No matching agent".to_owned(), "ask"),
        BindingStatus::Invalid(err) => (format!("Invalid filter: {err}"), "alarm"),
    };
    let access_note = match effective_members(binding, settings.members) {
        GroupMembers::Everyone => "everyone in group".to_owned(),
        GroupMembers::Listed => {
            let whitelist = effective_whitelist(binding, &settings.allowed_user_ids);
            if whitelist.is_empty() {
                "no users allowed".to_owned()
            } else {
                format!("users: {}", format_user_ids(whitelist))
            }
        }
    };
    let filter_summary = format_filter_summary(binding);
    let title = format!("Group {} · {filter_summary}", binding.chat_id);
    let text = format!("{status_text} · {access_note}");
    json!({
        "kind": "row",
        "kicker": source,
        "title": clip_line(&title, 160),
        "text": clip_line(&text, 200),
        "tone": tone,
    })
}

fn format_filter_summary(binding: &GroupBinding) -> String {
    let mut parts = Vec::new();
    if let Some(project) = &binding.project {
        parts.push(format!("project={project}"));
    }
    if let Some(title) = &binding.title {
        parts.push(format!("title=/{title}/"));
    }
    if let Some(id) = &binding.id {
        parts.push(format!("id={id}"));
    }
    if parts.is_empty() {
        "unbound".to_owned()
    } else {
        parts.join(", ")
    }
}

fn format_user_ids(ids: &[i64]) -> String {
    ids.iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn clip_line(text: &str, max: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_owned();
    }
    let end = trimmed
        .char_indices()
        .nth(max.saturating_sub(1))
        .map_or(trimmed.len(), |(idx, _)| idx);
    format!("{}…", &trimmed[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::BufReader, os::unix::net::UnixListener, thread};
    use vendetta_credentials::TokenSource;
    use vendetta_protocol::{Frame, ProviderId, Welcome, read_frame, write_frame};

    fn settings() -> Settings {
        serde_json::from_value(json!({
            "token": {"env": "TG_TOKEN"},
            "allowed_user_ids": [101, 202],
            "groups": [{
                "chat_id": -1001,
                "project": "vendetta",
                "title": "^ops$"
            }]
        }))
        .unwrap()
    }

    fn owner_taken(action: &str, args: Value, fields: Value) -> Value {
        json!({
            "call": 1,
            "page": "settings",
            "node": "btn",
            "action": action,
            "args": args,
            "context": {"fields": fields},
            "caller": {"owner": true}
        })
    }

    fn sample_live_agent(id: &str, key: &str, title: &str) -> AgentInfo {
        serde_json::from_value(json!({
            "id": id,
            "provider": ProviderId::new("codex").unwrap(),
            "session_id": format!("sess-{id}"),
            "title": title,
            "state": "input",
            "pid": 100,
            "process_key": format!("proc-{id}"),
            "project": "vendetta",
            "project_id": "pid-vendetta",
            "project_name": "Vendetta",
            "cwd": "/work/vendetta",
            "conversation_key": key
        }))
        .unwrap()
    }

    #[test]
    fn settings_and_chat_pages_validate_with_plugins_registry_and_settings_layout() {
        let s = settings();
        let bot = BotIdentity {
            id: 99,
            account: "99".into(),
            username: Some("group_bot".into()),
            has_topics_enabled: false,
        };
        let ui = vec![UiBinding {
            chat_id: -1002,
            project: None,
            title: None,
            id: Some("conv-1".into()),
            members: None,
            allowed_user_ids: vec![55],
            auto_resume: true,
            label: Some("team".into()),
        }];

        let contrib = contributions_payload();
        vendetta_plugins::ui::set_contributions(
            8801,
            "tg-group-layout",
            &contrib["contributions"],
            &contrib["on_demand"],
            &Value::Null,
        )
        .unwrap();

        let page = build_settings_page(Some(&bot), Some("poll timeout"), &s, &ui, &[], &[]);
        assert_eq!(page["version"], 1);
        assert_eq!(page["page"], "settings");
        assert_eq!(page["root"], "top");
        assert!(
            vendetta_plugins::ui::set_page(8801, "tg-group-layout", &page).unwrap(),
            "settings page failed plugin UI validation"
        );

        let nodes = page["nodes"].as_object().unwrap();
        // Root children are header + sections only.
        for child_key in nodes["top"]["children"].as_array().unwrap() {
            let child = &nodes[child_key.as_str().unwrap()];
            assert!(
                matches!(child["kind"].as_str(), Some("header" | "section")),
                "unexpected root child kind in {child_key}: {child}"
            );
            if child["kind"] == "section" {
                for sec_child_key in child["children"].as_array().unwrap() {
                    let sec_child = &nodes[sec_child_key.as_str().unwrap()];
                    assert!(
                        matches!(
                            sec_child["kind"].as_str(),
                            Some("button" | "list" | "empty" | "notice" | "text" | "toggle_row")
                        ),
                        "unexpected section child kind in {sec_child_key}: {sec_child}"
                    );
                }
            }
        }
        // UI rows live inside `ui-list` and have Edit whitelist + Remove (with `ask`) actions.
        assert_eq!(nodes["ui-list"]["kind"], "list");
        assert_eq!(nodes["ui-list"]["children"], json!(["ui-row-0"]));
        let actions = nodes["ui-row-0"]["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0]["label"], "Edit whitelist");
        assert!(actions[0]["ask"]["fields"].is_array());
        assert_eq!(actions[1]["label"], "Remove");
        assert_eq!(actions[1]["ask"]["choices"][0]["label"], "Remove");

        assert!(
            nodes["ui-section"]["subtitle"]
                .as_str()
                .is_some_and(|s| s.contains("Local to this worker") && s.contains("config.toml"))
        );
        assert!(nodes.get("ui-note").is_none());
        let empty_page = build_settings_page(Some(&bot), None, &s, &[], &[], &[]);
        assert!(vendetta_plugins::ui::set_page(8801, "tg-group-layout", &empty_page).unwrap());
        assert_eq!(
            empty_page["nodes"]["ui-empty"]["text"],
            "Bind a group here or from a chat's Telegram group menu."
        );

        let cpage_id = chat_page_id("conv-1");
        assert!(cpage_id.starts_with("chat-"));
        assert!(cpage_id.len() <= 64);
        let cpage = build_chat_page(&cpage_id, "conv-1", &s, &ui, &[], &[]);
        assert_eq!(cpage["version"], 1);
        assert_eq!(cpage["page"], cpage_id);
        assert!(cpage["nodes"].get("chat-stop-0").is_some());
        assert!(cpage["nodes"]["chat-stop-0"]["confirm"].is_string());
        assert!(vendetta_plugins::ui::set_page(8801, "tg-group-layout", &cpage).unwrap());
    }

    #[test]
    fn oversized_whitelist_prefill_is_omitted_and_passes_ui_validation() {
        let many_ids: Vec<i64> = (100_000..100_350).collect();
        let formatted = format_user_ids(&many_ids);
        assert!(formatted.len() > FIELD_MAX);

        let s: Settings = serde_json::from_value(json!({
            "token": {"env": "TG_TOKEN"},
            "allowed_user_ids": many_ids,
            "groups": []
        }))
        .unwrap();
        let ui = vec![UiBinding {
            chat_id: -1002,
            project: None,
            title: None,
            id: Some("conv-big".into()),
            members: None,
            allowed_user_ids: (200_000..200_350).collect(),
            auto_resume: true,
            label: None,
        }];

        let settings_page = build_settings_page(None, None, &s, &ui, &[], &[]);
        assert!(
            settings_page["nodes"]["add-binding"]["ask"]["fields"][3]
                .get("value")
                .is_none()
        );
        assert!(
            settings_page["nodes"]["ui-row-0"]["actions"][0]["ask"]["fields"][0]
                .get("value")
                .is_none()
        );
        vendetta_plugins::ui::set_page(8802, "tg-group-prefill", &settings_page).unwrap();

        let cpage_id = chat_page_id("conv-big");
        let chat_page = build_chat_page(&cpage_id, "conv-big", &s, &ui, &[], &[]);
        assert!(
            chat_page["nodes"]["chat-edit-0"]["ask"]["fields"][0]
                .get("value")
                .is_none()
        );
        assert!(
            chat_page["nodes"]["share-btn"]["ask"]["fields"][1]
                .get("value")
                .is_none()
        );
        vendetta_plugins::ui::set_page(8802, "tg-group-prefill", &chat_page).unwrap();
    }

    #[test]
    fn conflict_flags_alarm_in_settings_and_chat_pages() {
        let s = settings();
        let agents = vec![sample_live_agent("a1", "conv-ops", "ops")];
        // UI binding also resolves to conv-ops via id.
        let ui = vec![UiBinding {
            chat_id: -1009,
            project: None,
            title: None,
            id: Some("conv-ops".into()),
            members: None,
            allowed_user_ids: vec![55],
            auto_resume: true,
            label: None,
        }];

        let spage = build_settings_page(None, None, &s, &ui, &agents, &[]);
        assert_eq!(spage["nodes"]["conflict-notice"]["tone"], "alarm");
        assert_eq!(spage["nodes"]["toml-row-0"]["tone"], "alarm");
        assert_eq!(spage["nodes"]["ui-row-0"]["tone"], "alarm");
        vendetta_plugins::ui::set_page(8803, "tg-group-conflict", &spage).unwrap();

        let cpage_id = chat_page_id("conv-ops");
        let cpage = build_chat_page(&cpage_id, "conv-ops", &s, &ui, &agents, &[]);
        assert_eq!(cpage["nodes"]["conflict-notice"]["tone"], "alarm");
        assert_eq!(cpage["nodes"]["chat-toml-0"]["tone"], "alarm");
        assert_eq!(cpage["nodes"]["chat-ui-0"]["tone"], "alarm");
        vendetta_plugins::ui::set_page(8803, "tg-group-conflict", &cpage).unwrap();
    }

    #[test]
    fn mutations_enforce_exclusivity_edit_whitelist_and_remove() {
        let s = settings();
        let agents = vec![sample_live_agent("a1", "conv-ops", "ops")];
        let mut ui = Vec::new();

        // Reject TOML-bound chat_id
        let dup_toml = owner_taken(
            "add_binding",
            json!({}),
            json!({"chat_id": "-1001", "project": "", "target": "worker", "allowed_user_ids": "5"}),
        );
        let err = apply_mutation("add_binding", &dup_toml, &s, &mut ui, &agents, &[]).unwrap_err();
        assert_eq!(err.to_string(), "This Telegram group is already bound");

        // Reject share_chat targeting a conversation already bound by TOML regex `^ops$`
        let overlap_toml = owner_taken(
            "share_chat",
            json!({"conversation_key": "conv-ops"}),
            json!({"chat_id": "-1003", "allowed_user_ids": "5", "label": ""}),
        );
        let err =
            apply_mutation("share_chat", &overlap_toml, &s, &mut ui, &agents, &[]).unwrap_err();
        assert!(err.to_string().contains("already bound"));

        // Add UI binding for a distinct target
        let add_ok = owner_taken(
            "add_binding",
            json!({}),
            json!({"chat_id": "-1002", "project": "vendetta", "target": "id:conv-api", "allowed_user_ids": "11, 22"}),
        );
        apply_mutation("add_binding", &add_ok, &s, &mut ui, &agents, &[]).unwrap();
        assert_eq!(ui.len(), 1);
        assert_eq!(ui[0].chat_id, -1002);
        assert_eq!(ui[0].allowed_user_ids, vec![11, 22]);

        // Reject duplicate exact id in another group
        let dup_id = owner_taken(
            "add_binding",
            json!({}),
            json!({"chat_id": "-1004", "project": "", "target": "id:conv-api", "allowed_user_ids": "11"}),
        );
        let err = apply_mutation("add_binding", &dup_id, &s, &mut ui, &agents, &[]).unwrap_err();
        assert!(err.to_string().contains("already bound"));

        // Reject duplicate UI chat_id via share_chat
        let dup_ui = owner_taken(
            "share_chat",
            json!({"conversation_key": "conv-2"}),
            json!({"chat_id": "-1002", "allowed_user_ids": "11", "label": ""}),
        );
        let err = apply_mutation("share_chat", &dup_ui, &s, &mut ui, &agents, &[]).unwrap_err();
        assert_eq!(err.to_string(), "This Telegram group is already bound");

        // Edit whitelist + toggle allow_everyone
        let edit = owner_taken(
            "edit_whitelist",
            json!({"chat_id": -1002}),
            json!({"allowed_user_ids": "99", "allow_everyone": "true"}),
        );
        apply_mutation("edit_whitelist", &edit, &s, &mut ui, &agents, &[]).unwrap();
        assert_eq!(ui[0].allowed_user_ids, vec![99]);
        assert_eq!(ui[0].members, Some(GroupMembers::Everyone));

        // Page reflects everyone-mode in row text and toggle value
        let spage = build_settings_page(None, None, &s, &ui, &agents, &[]);
        assert!(
            spage["nodes"]["ui-row-0"]["text"]
                .as_str()
                .unwrap()
                .contains("everyone in group")
        );
        assert_eq!(
            spage["nodes"]["ui-row-0"]["actions"][0]["ask"]["fields"][1]["value"],
            true
        );

        // Toggle allow_everyone back off
        let edit_off = owner_taken(
            "edit_whitelist",
            json!({"chat_id": -1002}),
            json!({"allowed_user_ids": "99", "allow_everyone": "false"}),
        );
        apply_mutation("edit_whitelist", &edit_off, &s, &mut ui, &agents, &[]).unwrap();
        assert_eq!(ui[0].members, None);

        // Remove binding
        let remove = owner_taken("remove_binding", json!({"chat_id": -1002}), json!({}));
        apply_mutation("remove_binding", &remove, &s, &mut ui, &agents, &[]).unwrap();
        assert!(ui.is_empty());

        // Dummy use of TokenSource so test module checks Settings cleanly.
        let _ = TokenSource::Env { env: "X".into() };
    }

    #[test]
    fn handle_call_refuses_non_owner_ui_take_and_replies_with_error() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("ui.sock");
        let listener = UnixListener::bind(&sock).unwrap();

        let (reply_tx, reply_rx) = std::sync::mpsc::channel::<Value>();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            while let Ok(Some(frame)) = read_frame(&mut reader) {
                let Frame::Request { id, method, params } = frame else {
                    continue;
                };
                let reply = match method.as_str() {
                    "hello" => Ok(serde_json::to_value(Welcome {
                        protocol: vendetta_protocol::PROTOCOL,
                        tmux_socket: "/tmp/tmux".into(),
                        build: Default::default(),
                    })
                    .unwrap()),
                    "ui_take" => Ok(json!({
                        "call": params["call"],
                        "page": "settings",
                        "node": "add-binding",
                        "action": "add_binding",
                        "args": {},
                        "context": {"fields": {"chat_id": "-1002", "target": "api", "allowed_user_ids": "11"}},
                        "caller": {"owner": false}
                    })),
                    "ui_reply" => {
                        let _ = reply_tx.send(params);
                        Ok(json!({}))
                    }
                    _ => Ok(json!({})),
                };
                if write_frame(&mut writer, &Frame::response(id, reply, "too_large")).is_err() {
                    break;
                }
            }
        });

        let client = Client::connect(&sock, crate::PLUGIN).unwrap();
        let mut store = StateStore::open_in(tmp.path().join("state")).unwrap();
        let s = settings();
        let mut manager = UiManager::new();
        let changed = manager
            .handle_call(&client, 42, &s, &mut store, &[], &[])
            .unwrap();
        assert!(!changed);
        assert!(store.data.ui_bindings.is_empty());

        let reply = reply_rx.recv().unwrap();
        assert_eq!(reply["call"], 42);
        assert!(
            reply["error"]
                .as_str()
                .is_some_and(|e| e.contains("Only the owner"))
        );
    }
}
