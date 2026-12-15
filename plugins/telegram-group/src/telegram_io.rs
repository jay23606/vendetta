//! Inbound update filtering and outbound Bot API messaging for `telegram-group`.

use crate::config::{GroupBinding, GroupMembers, effective_members, effective_whitelist};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
#[cfg(test)]
use vendetta_telegram_bot::render::render_markdown_default;
use vendetta_telegram_bot::{
    api::{self, BotClient, BotIdentity, RequestBody, valid_username},
    render::Chunk,
};

/// Maximum characters kept from a quoted `reply_to_message` in memory.
pub const MAX_QUOTED_CHARS: usize = 2000;
const MAX_TRACKED_BOT_MESSAGES: usize = 256;

/// Tracks recent bot `message_id`s per chat so replies to bot messages are
/// recognized even when `reply_to_message.from` is absent or stripped.
#[derive(Default)]
pub struct BotMessageTracker {
    per_chat: HashMap<i64, VecDeque<i64>>,
}

impl BotMessageTracker {
    pub fn record(&mut self, chat_id: i64, message_id: i64) {
        if message_id <= 0 {
            return;
        }
        let ids = self.per_chat.entry(chat_id).or_default();
        if ids.contains(&message_id) {
            return;
        }
        if ids.len() >= MAX_TRACKED_BOT_MESSAGES {
            ids.pop_front();
        }
        ids.push_back(message_id);
    }

    pub fn contains(&self, chat_id: i64, message_id: i64) -> bool {
        self.per_chat
            .get(&chat_id)
            .is_some_and(|ids| ids.contains(&message_id))
    }
}

/// A decoded, authorized inbound Telegram group message addressed to the bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundMessage {
    pub update_id: i64,
    pub chat_id: i64,
    pub thread_id: Option<i64>,
    pub message_id: i64,
    pub user_id: i64,
    pub action: InboundAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboundAction {
    Status,
    Help,
    Prompt { text: String },
}

/// Result of decoding one Bot API `Update` object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedUpdate {
    pub update_id: i64,
    pub inbound: Option<InboundMessage>,
}

/// Decodes a single Bot API `Update`. Always returns `update_id` when valid so
/// the polling cursor advances past ignored updates.
pub fn decode_update<'a, F>(
    update: &Value,
    bot: &BotIdentity,
    find_binding: F,
    default_allowed_user_ids: &[i64],
    default_members: GroupMembers,
    tracker: &BotMessageTracker,
) -> Result<DecodedUpdate>
where
    F: FnOnce(i64) -> Option<&'a GroupBinding>,
{
    let update_id = update["update_id"]
        .as_i64()
        .filter(|id| *id >= 0 && *id < i64::MAX)
        .ok_or_else(|| anyhow::anyhow!("Telegram update is missing a valid update_id"))?;

    let Some(message) = update.get("message").filter(|m| m.is_object()) else {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    };
    // Strictly process only single-event `message` updates (no edited/service ambiguity).
    if !update.as_object().is_some_and(|obj| obj.len() == 2) {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }

    let Some(chat_id) = message["chat"]["id"].as_i64().filter(|id| *id < 0) else {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    };
    if let Some(chat_type) = message["chat"]["type"].as_str()
        && !matches!(chat_type, "group" | "supergroup")
    {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }
    let Some(binding) = find_binding(chat_id) else {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    };

    let Some(message_id) = message["message_id"].as_i64().filter(|id| *id > 0) else {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    };
    let thread_id = message["message_thread_id"].as_i64().filter(|id| *id > 0);

    // Reject bots and, in listed mode, users outside the binding's effective whitelist.
    let from = &message["from"];
    if !from.is_object()
        || from["is_bot"].as_bool() == Some(true)
        || (from.get("is_bot").is_some() && from["is_bot"].as_bool() != Some(false))
    {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }
    let Some(user_id) = from["id"].as_i64().filter(|id| *id > 0) else {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    };
    if effective_members(binding, default_members) == GroupMembers::Listed {
        let whitelist = effective_whitelist(binding, default_allowed_user_ids);
        if whitelist.is_empty() || !whitelist.contains(&user_id) {
            return Ok(DecodedUpdate {
                update_id,
                inbound: None,
            });
        }
    }

    // Extract text + entities (or caption + caption_entities).
    let (raw_text, entities) = if let Some(text) = message["text"].as_str() {
        (text, message["entities"].as_array())
    } else if let Some(caption) = message["caption"].as_str() {
        (caption, message["caption_entities"].as_array())
    } else {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    };

    let (mentioned, strip_spans) = find_bot_mentions(raw_text, entities, bot.username.as_deref());

    let reply = &message["reply_to_message"];
    let is_reply_to_bot = reply.is_object()
        && reply.get("forum_topic_created").is_none()
        && reply["chat"]["id"].as_i64().is_none_or(|id| id == chat_id)
        && (reply["from"]["id"].as_i64() == Some(bot.id)
            || reply["message_id"]
                .as_i64()
                .is_some_and(|id| tracker.contains(chat_id, id)));

    if !mentioned && !is_reply_to_bot {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }

    let cleaned = strip_byte_spans(raw_text, &strip_spans);
    let trimmed = cleaned.trim();

    let action = if is_command(trimmed, "/status") {
        InboundAction::Status
    } else if is_command(trimmed, "/help") {
        InboundAction::Help
    } else {
        let quoted = extract_quoted_reply(message);
        if trimmed.is_empty() && quoted.is_none() {
            return Ok(DecodedUpdate {
                update_id,
                inbound: None,
            });
        }
        let sender = format_sender(from, user_id);
        let text = match (trimmed.is_empty(), quoted) {
            (false, None) => format!("[Telegram {sender}]: {trimmed}"),
            (false, Some(q)) => format!("[Telegram {sender}]: {trimmed}\n\n[Replying to]: {q}"),
            (true, Some(q)) => format!("[Telegram {sender}] (replying to):\n{q}"),
            (true, None) => unreachable!("checked above"),
        };
        InboundAction::Prompt { text }
    };

    Ok(DecodedUpdate {
        update_id,
        inbound: Some(InboundMessage {
            update_id,
            chat_id,
            thread_id,
            message_id,
            user_id,
            action,
        }),
    })
}

fn is_command(text: &str, command: &str) -> bool {
    text == command
        || text
            .strip_prefix(command)
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

fn format_sender(from: &Value, user_id: i64) -> String {
    match from["username"]
        .as_str()
        .filter(|name| valid_username(name))
    {
        Some(username) => format!("@{username}"),
        None => format!("user {user_id}"),
    }
}

fn extract_quoted_reply(message: &Value) -> Option<String> {
    let reply = message.get("reply_to_message").filter(|r| r.is_object())?;
    let raw = message["quote"]["text"]
        .as_str()
        .or_else(|| reply["text"].as_str())
        .or_else(|| reply["caption"].as_str())?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(truncate_chars(trimmed, MAX_QUOTED_CHARS))
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let keep = max_chars.saturating_sub(1);
    let end = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(idx, _)| idx);
    format!("{}…", &text[..end])
}

/// Converts a UTF-16 `(offset, length)` span in `text` to UTF-8 `(byte_start, byte_end)`.
fn utf16_span_to_bytes(text: &str, offset: usize, length: usize) -> Option<(usize, usize)> {
    let end_u16 = offset.checked_add(length)?;
    let mut u16_pos = 0usize;
    let mut byte_start = None;
    let mut byte_end = None;

    for (idx, ch) in text.char_indices() {
        if u16_pos == offset && byte_start.is_none() {
            byte_start = Some(idx);
        }
        if u16_pos == end_u16 {
            byte_end = Some(idx);
            break;
        }
        u16_pos += ch.len_utf16();
        if u16_pos > offset && byte_start.is_none() {
            return None;
        }
        if u16_pos > end_u16 {
            return None;
        }
    }
    if u16_pos == offset && byte_start.is_none() {
        byte_start = Some(text.len());
    }
    if u16_pos == end_u16 && byte_end.is_none() {
        byte_end = Some(text.len());
    }
    match (byte_start, byte_end) {
        (Some(s), Some(e)) if s <= e => Some((s, e)),
        _ => None,
    }
}

fn find_bot_mentions(
    text: &str,
    entities: Option<&Vec<Value>>,
    bot_username: Option<&str>,
) -> (bool, Vec<(usize, usize)>) {
    let Some(bot_username) = bot_username.filter(|u| !u.is_empty()) else {
        return (false, Vec::new());
    };
    let Some(entities) = entities else {
        return (false, Vec::new());
    };
    let mut mentioned = false;
    let mut spans = Vec::new();
    for entity in entities {
        let Some(kind) = entity["type"].as_str() else {
            continue;
        };
        let (Some(offset), Some(length)) = (
            entity["offset"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok()),
            entity["length"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok()),
        ) else {
            continue;
        };
        let Some((start, end)) = utf16_span_to_bytes(text, offset, length) else {
            continue;
        };
        let slice = &text[start..end];
        match kind {
            "mention" => {
                if slice
                    .strip_prefix('@')
                    .is_some_and(|u| u.eq_ignore_ascii_case(bot_username))
                {
                    mentioned = true;
                    spans.push((start, end));
                }
            }
            "bot_command" => {
                if let Some((cmd, target)) = slice.split_once('@')
                    && target.eq_ignore_ascii_case(bot_username)
                {
                    mentioned = true;
                    spans.push((start + cmd.len(), end));
                }
            }
            _ => {}
        }
    }
    (mentioned, spans)
}

fn strip_byte_spans(text: &str, spans: &[(usize, usize)]) -> String {
    if spans.is_empty() {
        return text.to_owned();
    }
    let mut sorted = spans.to_vec();
    sorted.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (start, end) in sorted {
        if start < cursor || end > text.len() {
            continue;
        }
        out.push_str(&text[cursor..start]);
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    // Collapse horizontal whitespace runs introduced by stripping a mention, keeping newlines.
    out.lines()
        .map(|line| {
            let mut normalized = String::with_capacity(line.len());
            let mut prev_space = false;
            for ch in line.trim().chars() {
                if ch == ' ' || ch == '\t' {
                    if !prev_space {
                        normalized.push(' ');
                        prev_space = true;
                    }
                } else {
                    normalized.push(ch);
                    prev_space = false;
                }
            }
            normalized
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// Calls `getUpdates` with an explicit long-poll deadline covering `timeout_secs`.
pub fn get_updates_long_poll(
    bot: &BotClient,
    offset: Option<i64>,
    timeout_secs: u64,
) -> Result<Vec<Value>> {
    let mut payload = json!({
        "timeout": timeout_secs,
        "limit": 100,
        "allowed_updates": ["message"],
    });
    if let Some(offset) = offset {
        ensure!(
            offset >= 0,
            "Telegram polling offset must not discard pending updates"
        );
        payload["offset"] = json!(offset);
    }
    let deadline = if timeout_secs == 0 {
        bot.deadline()
    } else {
        Instant::now() + Duration::from_secs(timeout_secs.saturating_add(10))
    };
    let result = bot.request_body("getUpdates", RequestBody::Json(&payload), deadline)?;
    let updates = result
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("Telegram getUpdates returned a non-array result"))?;
    ensure!(
        updates.len() <= 100,
        "Telegram getUpdates returned an oversized batch"
    );
    Ok(updates.clone())
}

/// Sends a Markdown message rendered into `<= 4000` UTF-16 unit chunks, falling
/// back to plain text if Telegram refuses entity formatting.
#[cfg(test)]
pub fn send_markdown_reply(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    markdown_text: &str,
) -> Result<Vec<i64>> {
    let chunks = render_markdown_default(markdown_text);
    send_chunks(
        bot,
        tracker,
        chat_id,
        thread_id,
        reply_to_message_id,
        &chunks,
    )
}

/// Sends a single rendered [`Chunk`] via `sendMessage`, falling back once to
/// plain text only if Telegram refuses entity formatting (`Refused { retry_after: None }`).
pub fn send_chunk(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    chunk: &Chunk,
) -> Result<Option<i64>> {
    if chunk.text.trim().is_empty() {
        return Ok(None);
    }
    let mut payload = json!({
        "chat_id": chat_id,
        "text": chunk.text,
        "link_preview_options": {"is_disabled": true},
    });
    if !chunk.entities.is_empty() {
        payload["entities"] = json!(chunk.entities);
    }
    if let Some(tid) = thread_id {
        payload["message_thread_id"] = json!(tid);
    }
    if let Some(rid) = reply_to_message_id {
        payload["reply_to_message_id"] = json!(rid);
    }
    let response = match bot.request("sendMessage", &payload) {
        Ok(result) => result,
        Err(error)
            if error
                .downcast_ref::<api::Refused>()
                .is_some_and(|refused| refused.retry_after.is_none())
                && payload.get("entities").is_some() =>
        {
            // Entity formatting was refused; retry once as plain text without entities.
            let mut plain_payload = payload.clone();
            if let Some(map) = plain_payload.as_object_mut() {
                map.remove("entities");
            }
            bot.request("sendMessage", &plain_payload)?
        }
        Err(error) => return Err(error),
    };
    let msg_id = response["message_id"].as_i64().filter(|id| *id > 0);
    if let Some(id) = msg_id {
        tracker.record(chat_id, id);
    }
    Ok(msg_id)
}

#[cfg(test)]
fn send_chunks(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    chunks: &[Chunk],
) -> Result<Vec<i64>> {
    let mut sent_ids = Vec::with_capacity(chunks.len());
    let mut first = true;
    for chunk in chunks {
        if chunk.text.trim().is_empty() {
            continue;
        }
        let rid = if first {
            first = false;
            reply_to_message_id
        } else {
            None
        };
        if let Some(msg_id) = send_chunk(bot, tracker, chat_id, thread_id, rid, chunk)? {
            sent_ids.push(msg_id);
        }
    }
    Ok(sent_ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read as _, Write as _},
        net::TcpListener,
        sync::{Arc, atomic::AtomicBool},
    };

    fn bot_identity() -> BotIdentity {
        BotIdentity {
            id: 999,
            account: "999".into(),
            username: Some("my_group_bot".into()),
            has_topics_enabled: false,
        }
    }

    fn binding(chat_id: i64, allowed: Vec<i64>) -> GroupBinding {
        GroupBinding {
            chat_id,
            project: None,
            title: Some("worker".into()),
            id: None,
            members: None,
            allowed_user_ids: allowed,
            auto_resume: true,
            label: None,
        }
    }

    fn group_msg(chat_id: i64, user_id: i64, text: &str, entities: Value) -> Value {
        json!({
            "update_id": 100,
            "message": {
                "message_id": 55,
                "from": {"id": user_id, "is_bot": false, "username": "alice"},
                "chat": {"id": chat_id, "type": "supergroup"},
                "date": 1700000000,
                "text": text,
                "entities": entities,
            }
        })
    }

    #[test]
    fn gating_rejects_unbound_chat_bots_unauthorized_and_unaddressed_messages() {
        let bot = bot_identity();
        let b = binding(-1001, vec![42]);
        let tracker = BotMessageTracker::default();
        let find = |cid| (cid == b.chat_id).then_some(&b);

        // Wrong chat_id
        let u = group_msg(
            -1002,
            42,
            "@my_group_bot hi",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        assert!(
            decode_update(&u, &bot, find, &[], GroupMembers::Listed, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Bot sender
        let mut u = group_msg(
            -1001,
            42,
            "@my_group_bot hi",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        u["message"]["from"]["is_bot"] = json!(true);
        assert!(
            decode_update(&u, &bot, find, &[], GroupMembers::Listed, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Non-whitelisted user
        let u = group_msg(
            -1001,
            777,
            "@my_group_bot hi",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        assert!(
            decode_update(&u, &bot, find, &[42], GroupMembers::Listed, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Empty both per-group and global whitelists -> deny all
        let b_empty = binding(-1001, vec![]);
        let u = group_msg(
            -1001,
            42,
            "@my_group_bot hi",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        assert!(
            decode_update(
                &u,
                &bot,
                |_| Some(&b_empty),
                &[],
                GroupMembers::Listed,
                &tracker
            )
            .unwrap()
            .inbound
            .is_none()
        );

        // Unmentioned non-reply message
        let u = group_msg(-1001, 42, "just chatting", json!([]));
        assert!(
            decode_update(&u, &bot, find, &[], GroupMembers::Listed, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Reply to another user without mentioning bot -> ignored
        let mut u = group_msg(-1001, 42, "agree", json!([]));
        u["message"]["reply_to_message"] = json!({
            "message_id": 10,
            "from": {"id": 88, "is_bot": false},
            "chat": {"id": -1001, "type": "supergroup"},
            "text": "someone else"
        });
        assert!(
            decode_update(&u, &bot, find, &[], GroupMembers::Listed, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );
    }

    #[test]
    fn everyone_mode_accepts_unlisted_human_but_keeps_all_other_guards() {
        let bot = bot_identity();
        let mut b = binding(-1001, vec![]);
        b.members = Some(GroupMembers::Everyone);
        let tracker = BotMessageTracker::default();
        let find = |cid| (cid == b.chat_id).then_some(&b);

        // Unlisted human mentioning the bot is accepted.
        let u = group_msg(
            -1001,
            888,
            "@my_group_bot hello",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        let inbound = decode_update(&u, &bot, find, &[], GroupMembers::Listed, &tracker)
            .unwrap()
            .inbound
            .unwrap();
        assert_eq!(inbound.user_id, 888);
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: hello".into()
            }
        );

        // Unlisted human via top-level default `GroupMembers::Everyone` when binding omits `members`.
        let b_inherit = binding(-1001, vec![]);
        let inbound = decode_update(
            &u,
            &bot,
            |cid| (cid == b_inherit.chat_id).then_some(&b_inherit),
            &[],
            GroupMembers::Everyone,
            &tracker,
        )
        .unwrap()
        .inbound
        .unwrap();
        assert_eq!(inbound.user_id, 888);

        // Per-group `Listed` overrides top-level `Everyone`.
        let mut b_listed = binding(-1001, vec![42]);
        b_listed.members = Some(GroupMembers::Listed);
        assert!(
            decode_update(
                &u,
                &bot,
                |cid| (cid == b_listed.chat_id).then_some(&b_listed),
                &[],
                GroupMembers::Everyone,
                &tracker,
            )
            .unwrap()
            .inbound
            .is_none()
        );

        // Bots are still rejected in everyone-mode.
        let mut bot_msg = group_msg(
            -1001,
            888,
            "@my_group_bot hello",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        bot_msg["message"]["from"]["is_bot"] = json!(true);
        assert!(
            decode_update(&bot_msg, &bot, find, &[], GroupMembers::Everyone, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Unbound chat is still rejected in everyone-mode.
        let unbound = group_msg(
            -9999,
            888,
            "@my_group_bot hello",
            json!([{"type": "mention", "offset": 0, "length": 13}]),
        );
        assert!(
            decode_update(&unbound, &bot, find, &[], GroupMembers::Everyone, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Message without mention or reply to bot is still rejected in everyone-mode.
        let unaddressed = group_msg(-1001, 888, "just chatting", json!([]));
        assert!(
            decode_update(
                &unaddressed,
                &bot,
                find,
                &[],
                GroupMembers::Everyone,
                &tracker
            )
            .unwrap()
            .inbound
            .is_none()
        );
    }

    #[test]
    fn forum_supergroup_topics_preserve_thread_id_for_mentions_and_bot_replies() {
        let bot = bot_identity();
        let mut b = binding(-1001, vec![]);
        b.members = Some(GroupMembers::Everyone);
        let mut tracker = BotMessageTracker::default();
        tracker.record(-1001, 444);
        let find = |cid| (cid == b.chat_id).then_some(&b);

        // Mention inside a forum topic (with is_forum=true and forum_topic_created stub).
        let mention_in_topic = json!({
            "update_id": 200,
            "message": {
                "message_id": 101,
                "message_thread_id": 77,
                "from": {"id": 888, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup", "is_forum": true},
                "date": 1700000000,
                "reply_to_message": {
                    "message_id": 77,
                    "from": {"id": bot.id, "is_bot": true},
                    "chat": {"id": -1001, "type": "supergroup", "is_forum": true},
                    "forum_topic_created": {"name": "Deploy", "icon_color": 7322096}
                },
                "text": "@my_group_bot status?",
                "entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        let inbound = decode_update(
            &mention_in_topic,
            &bot,
            find,
            &[],
            GroupMembers::Listed,
            &tracker,
        )
        .unwrap()
        .inbound
        .unwrap();
        assert_eq!(inbound.thread_id, Some(77));
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: status?".into()
            }
        );

        // Plain message in the same topic (even with forum_topic_created stub) is ignored.
        let plain_in_topic = json!({
            "update_id": 201,
            "message": {
                "message_id": 102,
                "message_thread_id": 77,
                "from": {"id": 888, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup", "is_forum": true},
                "date": 1700000001,
                "reply_to_message": {
                    "message_id": 77,
                    "from": {"id": bot.id, "is_bot": true},
                    "chat": {"id": -1001, "type": "supergroup", "is_forum": true},
                    "forum_topic_created": {"name": "Deploy", "icon_color": 7322096}
                },
                "text": "just talking in topic"
            }
        });
        assert!(
            decode_update(
                &plain_in_topic,
                &bot,
                find,
                &[],
                GroupMembers::Listed,
                &tracker
            )
            .unwrap()
            .inbound
            .is_none()
        );

        // Reply to a bot message inside the forum topic counts and preserves thread_id.
        let reply_in_topic = json!({
            "update_id": 202,
            "message": {
                "message_id": 103,
                "message_thread_id": 77,
                "from": {"id": 888, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup", "is_forum": true},
                "date": 1700000002,
                "reply_to_message": {
                    "message_id": 444,
                    "message_thread_id": 77,
                    "chat": {"id": -1001, "type": "supergroup", "is_forum": true},
                    "text": "Previous bot reply"
                },
                "text": "follow up"
            }
        });
        let inbound = decode_update(
            &reply_in_topic,
            &bot,
            find,
            &[],
            GroupMembers::Listed,
            &tracker,
        )
        .unwrap()
        .inbound
        .unwrap();
        assert_eq!(inbound.thread_id, Some(77));
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: follow up\n\n[Replying to]: Previous bot reply".into()
            }
        );
    }

    #[test]
    fn mention_stripping_utf16_and_commands_work() {
        let bot = bot_identity();
        let b = binding(-1001, vec![]);
        let tracker = BotMessageTracker::default();
        let find = |cid| (cid == b.chat_id).then_some(&b);

        // Emoji before mention shifts UTF-16 offset by 2.
        let text = "🚀 @MY_GROUP_BOT check status";
        let offset = "🚀 ".encode_utf16().count();
        let length = "@MY_GROUP_BOT".encode_utf16().count();
        let u = group_msg(
            -1001,
            42,
            text,
            json!([{"type": "mention", "offset": offset, "length": length}]),
        );
        let decoded = decode_update(&u, &bot, find, &[42], GroupMembers::Listed, &tracker).unwrap();
        let inbound = decoded.inbound.unwrap();
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: 🚀 check status".into()
            }
        );

        // /status@my_group_bot local command
        let u = group_msg(
            -1001,
            42,
            "/status@my_group_bot",
            json!([{"type": "bot_command", "offset": 0, "length": 20}]),
        );
        let inbound = decode_update(&u, &bot, find, &[42], GroupMembers::Listed, &tracker)
            .unwrap()
            .inbound
            .unwrap();
        assert_eq!(inbound.action, InboundAction::Status);

        // /help@other_bot ignored
        let u = group_msg(
            -1001,
            42,
            "/help@other_bot",
            json!([{"type": "bot_command", "offset": 0, "length": 15}]),
        );
        assert!(
            decode_update(&u, &bot, find, &[42], GroupMembers::Listed, &tracker)
                .unwrap()
                .inbound
                .is_none()
        );
    }

    #[test]
    fn reply_to_bot_or_tracked_message_includes_bounded_quote_and_sender_fallback() {
        let bot = bot_identity();
        let b = binding(-1001, vec![99]);
        let mut tracker = BotMessageTracker::default();
        tracker.record(-1001, 444);
        let find = |cid| (cid == b.chat_id).then_some(&b);

        let long_quote = "x".repeat(2500);
        let u = json!({
            "update_id": 101,
            "message": {
                "message_id": 56,
                "from": {"id": 99, "is_bot": false},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000001,
                "text": "why did it fail?",
                "reply_to_message": {
                    "message_id": 444,
                    "chat": {"id": -1001, "type": "supergroup"},
                    "text": long_quote,
                }
            }
        });
        let inbound = decode_update(&u, &bot, find, &[], GroupMembers::Listed, &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { text } => {
                assert!(
                    text.starts_with("[Telegram user 99]: why did it fail?\n\n[Replying to]: ")
                );
                let quoted = text.split("[Replying to]: ").nth(1).unwrap();
                assert_eq!(quoted.chars().count(), MAX_QUOTED_CHARS);
                assert!(quoted.ends_with('…'));
            }
            other => panic!("expected Prompt, got {other:?}"),
        }
    }

    fn spawn_scripted_http(
        replies: Vec<(u16, Value)>,
    ) -> (String, std::sync::mpsc::Receiver<(String, Value)>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let n = stream.read(&mut tmp).unwrap();
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&buf[..hdr_end]);
                        let content_len = headers
                            .lines()
                            .find_map(|line| {
                                let (k, v) = line.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if buf.len() >= hdr_end + 4 + content_len {
                            let path = headers
                                .lines()
                                .next()
                                .unwrap_or("")
                                .split_whitespace()
                                .nth(1)
                                .unwrap_or("")
                                .to_owned();
                            let body_bytes = &buf[hdr_end + 4..hdr_end + 4 + content_len];
                            let payload: Value =
                                serde_json::from_slice(body_bytes).unwrap_or(Value::Null);
                            let _ = tx.send((path, payload));
                            break;
                        }
                    }
                }
                let raw = serde_json::to_string(&body).unwrap();
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{raw}",
                    raw.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });
        (format!("http://{addr}"), rx)
    }

    #[test]
    fn outbound_chunks_markdown_sets_reply_to_and_falls_back_on_refused_entities() {
        let token = format!("123:{}", "a".repeat(35));
        let (base, rx) = spawn_scripted_http(vec![
            (
                400,
                json!({"ok": false, "error_code": 400, "description": "Bad Request: can't parse entities"}),
            ),
            (
                200,
                json!({"ok": true, "result": {"message_id": 701, "chat": {"id": -1001}}}),
            ),
        ]);
        let bot = BotClient::for_test(&token, &base, Arc::new(AtomicBool::new(false))).unwrap();
        let mut tracker = BotMessageTracker::default();
        let sent = send_markdown_reply(
            &bot,
            &mut tracker,
            -1001,
            Some(12),
            Some(55),
            "**bold** text",
        )
        .unwrap();
        assert_eq!(sent, vec![701]);
        assert!(tracker.contains(-1001, 701));

        let (_, first) = rx.recv().unwrap();
        assert!(first.get("entities").is_some());
        assert_eq!(first["reply_to_message_id"], 55);
        assert_eq!(first["message_thread_id"], 12);
        assert_eq!(first["link_preview_options"], json!({"is_disabled": true}));

        let (_, second) = rx.recv().unwrap();
        assert!(second.get("entities").is_none());
        assert_eq!(second["text"], "bold text");
        assert_eq!(second["reply_to_message_id"], 55);
    }

    #[test]
    fn rate_limit_429_does_not_strip_entities_and_preserves_retry_after() {
        let token = format!("123:{}", "a".repeat(35));
        let (base, rx) = spawn_scripted_http(vec![(
            429,
            json!({
                "ok": false,
                "error_code": 429,
                "description": "Too Many Requests: retry after 5",
                "parameters": {"retry_after": 5}
            }),
        )]);
        let bot = BotClient::for_test(&token, &base, Arc::new(AtomicBool::new(false))).unwrap();
        let mut tracker = BotMessageTracker::default();
        let chunks = render_markdown_default("**bold**");
        let err =
            send_chunk(&bot, &mut tracker, -1001, Some(12), Some(55), &chunks[0]).unwrap_err();
        let refused = err
            .downcast_ref::<api::Refused>()
            .expect("expected Refused");
        assert_eq!(refused.retry_after, Some(Duration::from_secs(5)));

        // Exactly one HTTP call (no entity-stripping retry on 429).
        let (_, sent) = rx.recv().unwrap();
        assert!(sent.get("entities").is_some());
        assert!(rx.try_recv().is_err());
    }
}
