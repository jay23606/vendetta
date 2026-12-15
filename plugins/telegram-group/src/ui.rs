//! Plugin UI builder and `ui_call` / `ui_wanted` handlers for `telegram-group`.
//!
//! Publishes:
//! - `settings` slot contribution -> `"settings"` page
//! - `chat_menu` slot contribution -> `"chat-<slug>"` on-demand pages

use crate::{
    config::{GroupBinding, Settings, effective_whitelist, validate_binding, validate_label},
    resolve::{Resolution, resolve_binding},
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

        let result = apply_mutation(action, taken, settings, &mut state.data.ui_bindings)?;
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
                allowed_user_ids,
                auto_resume: true,
                label: None,
            };
            validate_binding(&binding)?;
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
            let label = parse_optional_trimmed(fields["label"].as_str());
            if let Some(ref lbl) = label {
                validate_label(lbl)?;
            }
            let binding = UiBinding {
                chat_id,
                project: None,
                title: None,
                id: Some(conversation_key.to_owned()),
                allowed_user_ids,
                auto_resume: true,
                label,
            };
            validate_binding(&binding)?;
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
    // Two independent 64-bit FNV-1a passes give 16 lowercase hex chars matching `word()`.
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
        top_children.push("bot-error".into());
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
        for (idx, binding) in settings.groups.iter().enumerate() {
            let key = format!("toml-row-{idx}");
            nodes.insert(
                key.clone(),
                binding_row(binding, settings, agents, history, "config.toml"),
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
    let mut ui_children = Vec::new();
    let default_uids = format_user_ids(&settings.allowed_user_ids);
    let mut add_fields = vec![
        json!({"id": "chat_id", "label": "Group chat ID", "placeholder": "-1001234567890"}),
        json!({"id": "project", "label": "Project (optional)", "placeholder": "vendetta"}),
        json!({"id": "target", "label": "Title regex or agent ID", "placeholder": "my-agent"}),
    ];
    let mut uid_field = json!({
        "id": "allowed_user_ids",
        "label": "Allowed user IDs (comma-separated)",
        "placeholder": if default_uids.is_empty() { "123456789" } else { default_uids.as_str() }
    });
    if !default_uids.is_empty() {
        uid_field["value"] = json!(default_uids);
    }
    add_fields.push(uid_field);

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
        for (idx, binding) in ui_bindings.iter().enumerate() {
            let row_key = format!("ui-row-{idx}");
            nodes.insert(
                row_key.clone(),
                binding_row(binding, settings, agents, history, "App binding"),
            );
            ui_children.push(row_key);

            let edit_key = format!("ui-edit-{idx}");
            let current_uids = format_user_ids(&binding.allowed_user_ids);
            let mut edit_field = json!({
                "id": "allowed_user_ids",
                "label": "Allowed user IDs (comma-separated)",
                "placeholder": if default_uids.is_empty() { "123456789" } else { default_uids.as_str() }
            });
            if !current_uids.is_empty() {
                edit_field["value"] = json!(current_uids);
            }
            nodes.insert(
                edit_key.clone(),
                json!({
                    "kind": "button",
                    "label": "Edit whitelist",
                    "style": "secondary",
                    "on": {"action": "edit_whitelist", "args": {"chat_id": binding.chat_id}},
                    "ask": {
                        "title": format!("Whitelist for group {}", binding.chat_id),
                        "text": "Comma-separated positive Telegram user IDs (leave blank to use defaults).",
                        "fields": [edit_field],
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

            let remove_key = format!("ui-remove-{idx}");
            nodes.insert(
                remove_key.clone(),
                json!({
                    "kind": "button",
                    "label": "Remove",
                    "style": "ghost",
                    "on": {"action": "remove_binding", "args": {"chat_id": binding.chat_id}},
                    "confirm": format!("Remove Telegram group binding {}?", binding.chat_id)
                }),
            );

            let bar_key = format!("ui-actions-{idx}");
            nodes.insert(
                bar_key.clone(),
                json!({"kind": "stack", "axis": "row", "children": [edit_key, remove_key]}),
            );
            ui_children.push(bar_key);
        }
    }
    nodes.insert(
        "ui-section".into(),
        json!({"kind": "section", "title": "App bindings", "children": ui_children}),
    );
    top_children.push("ui-section".into());

    nodes.insert(
        "top".into(),
        json!({"kind": "stack", "axis": "column", "children": top_children}),
    );

    json!({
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

    let matching_toml: Vec<&GroupBinding> = settings
        .groups
        .iter()
        .filter(|b| binding_targets_conversation(b, conversation_key, agents, history))
        .collect();
    let matching_ui: Vec<&UiBinding> = ui_bindings
        .iter()
        .filter(|b| binding_targets_conversation(b, conversation_key, agents, history))
        .collect();

    let total_matches = matching_toml.len() + matching_ui.len();
    let subtitle = if total_matches == 0 {
        "Not shared to a Telegram group".to_owned()
    } else if total_matches == 1 {
        let cid = matching_toml
            .first()
            .or_else(|| matching_ui.first())
            .map(|b| b.chat_id)
            .unwrap_or_default();
        format!("Shared in Telegram group {cid}")
    } else {
        format!("Shared in {total_matches} Telegram groups")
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

    let default_uids = format_user_ids(&settings.allowed_user_ids);
    let mut active_children = Vec::new();

    for (idx, binding) in matching_toml.iter().enumerate() {
        let key = format!("chat-toml-{idx}");
        nodes.insert(
            key.clone(),
            binding_row(
                binding,
                settings,
                agents,
                history,
                "config.toml (read-only)",
            ),
        );
        active_children.push(key);
    }

    for (idx, binding) in matching_ui.iter().enumerate() {
        let row_key = format!("chat-ui-{idx}");
        nodes.insert(
            row_key.clone(),
            binding_row(binding, settings, agents, history, "App binding"),
        );
        active_children.push(row_key);

        let edit_key = format!("chat-edit-{idx}");
        let current_uids = format_user_ids(&binding.allowed_user_ids);
        let mut edit_field = json!({
            "id": "allowed_user_ids",
            "label": "Allowed user IDs (comma-separated)",
            "placeholder": if default_uids.is_empty() { "123456789" } else { default_uids.as_str() }
        });
        if !current_uids.is_empty() {
            edit_field["value"] = json!(current_uids);
        }
        nodes.insert(
            edit_key.clone(),
            json!({
                "kind": "button",
                "label": "Edit whitelist",
                "style": "secondary",
                "on": {"action": "edit_whitelist", "args": {"chat_id": binding.chat_id}},
                "ask": {
                    "title": format!("Whitelist for group {}", binding.chat_id),
                    "text": "Comma-separated positive Telegram user IDs (leave blank to use defaults).",
                    "fields": [edit_field],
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

    let mut uid_field = json!({
        "id": "allowed_user_ids",
        "label": "Allowed user IDs (comma-separated)",
        "placeholder": if default_uids.is_empty() { "123456789" } else { default_uids.as_str() }
    });
    if !default_uids.is_empty() {
        uid_field["value"] = json!(default_uids);
    }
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
                    {"id": "label", "label": "Prompt label (optional)", "placeholder": "Telegram group"}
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
        "page": page_id,
        "title": "Telegram group",
        "root": "top",
        "nodes": nodes,
    })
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
    settings: &Settings,
    agents: &[AgentInfo],
    history: &[HistoryListing],
    source: &str,
) -> Value {
    let (status_text, tone) = match resolve_binding(binding, agents, history) {
        Ok(Resolution::Exact(target)) => {
            let label = if target.title().trim().is_empty() {
                target.conversation_key()
            } else {
                target.title()
            };
            let tone = if target.is_live() { "ok" } else { "ask" };
            (format!("{} · {label}", target.state_summary()), tone)
        }
        Ok(Resolution::Ambiguous(n)) => (format!("Ambiguous ({n} matches)"), "alarm"),
        Ok(Resolution::None) => ("No matching agent".to_owned(), "ask"),
        Err(err) => (format!("Invalid filter: {err}"), "alarm"),
    };
    let whitelist = effective_whitelist(binding, &settings.allowed_user_ids);
    let whitelist_note = if whitelist.is_empty() {
        "no users allowed".to_owned()
    } else {
        format!("users: {}", format_user_ids(whitelist))
    };
    let filter_summary = format_filter_summary(binding);
    let title = format!("Group {} · {filter_summary}", binding.chat_id);
    let text = format!("{status_text} · {whitelist_note}");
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
    use vendetta_credentials::TokenSource;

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

    #[test]
    fn settings_and_chat_pages_respect_ui_bounds_and_allowed_kinds() {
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
            allowed_user_ids: vec![55],
            auto_resume: true,
            label: Some("team".into()),
        }];

        let page = build_settings_page(Some(&bot), None, &s, &ui, &[], &[]);
        assert_eq!(page["page"], "settings");
        assert_eq!(page["root"], "top");
        let nodes = page["nodes"].as_object().unwrap();
        for (k, node) in nodes {
            let kind = node["kind"].as_str().unwrap();
            assert!(
                matches!(
                    kind,
                    "stack" | "header" | "section" | "list" | "row" | "button" | "notice" | "empty"
                ),
                "unexpected kind {kind} in settings page node {k}"
            );
            if let Some(ask) = node.get("ask") {
                assert!(ask["fields"].as_array().is_some_and(|f| f.len() <= 4));
                assert!(
                    ask["choices"]
                        .as_array()
                        .is_some_and(|c| (1..=4).contains(&c.len()))
                );
            }
        }

        let cpage_id = chat_page_id("conv-1");
        assert!(cpage_id.starts_with("chat-"));
        assert!(cpage_id.len() <= 64);
        let cpage = build_chat_page(&cpage_id, "conv-1", &s, &ui, &[], &[]);
        assert_eq!(cpage["page"], cpage_id);
        assert!(cpage["nodes"].get("chat-stop-0").is_some());
        assert!(cpage["nodes"]["chat-stop-0"]["confirm"].is_string());
    }

    #[test]
    fn mutations_enforce_unique_chat_id_and_edit_whitelist_and_remove() {
        let s = settings();
        let mut ui = Vec::new();

        // Reject TOML-bound chat_id
        let dup_toml = owner_taken(
            "add_binding",
            json!({}),
            json!({"chat_id": "-1001", "project": "", "target": "worker", "allowed_user_ids": "5"}),
        );
        let err = apply_mutation("add_binding", &dup_toml, &s, &mut ui).unwrap_err();
        assert_eq!(err.to_string(), "This Telegram group is already bound");

        // Add UI binding
        let add_ok = owner_taken(
            "add_binding",
            json!({}),
            json!({"chat_id": "-1002", "project": "vendetta", "target": "^api$", "allowed_user_ids": "11, 22"}),
        );
        apply_mutation("add_binding", &add_ok, &s, &mut ui).unwrap();
        assert_eq!(ui.len(), 1);
        assert_eq!(ui[0].chat_id, -1002);
        assert_eq!(ui[0].allowed_user_ids, vec![11, 22]);

        // Reject duplicate UI chat_id via share_chat
        let dup_ui = owner_taken(
            "share_chat",
            json!({"conversation_key": "conv-2"}),
            json!({"chat_id": "-1002", "allowed_user_ids": "11", "label": ""}),
        );
        let err = apply_mutation("share_chat", &dup_ui, &s, &mut ui).unwrap_err();
        assert_eq!(err.to_string(), "This Telegram group is already bound");

        // Edit whitelist
        let edit = owner_taken(
            "edit_whitelist",
            json!({"chat_id": -1002}),
            json!({"allowed_user_ids": "99"}),
        );
        apply_mutation("edit_whitelist", &edit, &s, &mut ui).unwrap();
        assert_eq!(ui[0].allowed_user_ids, vec![99]);

        // Remove binding
        let remove = owner_taken("remove_binding", json!({"chat_id": -1002}), json!({}));
        apply_mutation("remove_binding", &remove, &s, &mut ui).unwrap();
        assert!(ui.is_empty());

        // Dummy use of TokenSource so test module checks Settings cleanly.
        let _ = TokenSource::Env { env: "X".into() };
    }
}
