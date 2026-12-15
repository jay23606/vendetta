//! Inbound update filtering and outbound Bot API messaging for `telegram-group`.

use crate::config::{GroupBinding, effective_whitelist};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use vendetta_chat_router::{MAX_DOCUMENT_BYTES, RemoteDocument, RemotePhoto, RemoteVoice};
use vendetta_media::{Image, MAX_IMAGE_BYTES};
#[cfg(test)]
use vendetta_telegram_bot::render::render_markdown_default;
use vendetta_telegram_bot::{
    api::{
        self, BotClient, BotIdentity, FILE_TIMEOUT, MAX_VOICE_REFERENCE, MediaGroupPhoto,
        RequestBody, file_reference, pick_largest_photo, valid_username,
    },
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

/// A document attachment queued for download into the private media store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupDocument {
    pub label: String,
    pub document: RemoteDocument,
    pub caption: Option<String>,
}

/// Media attachments decoded from an inbound Telegram group message or album.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InboundMedia {
    pub photos: Vec<RemotePhoto>,
    pub documents: Vec<GroupDocument>,
    pub voices: Vec<RemoteVoice>,
}

impl InboundMedia {
    pub fn is_empty(&self) -> bool {
        self.photos.is_empty() && self.documents.is_empty() && self.voices.is_empty()
    }
}

/// One member of a Telegram media group (`media_group_id`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumMember {
    pub media_group_id: String,
    pub addressed: bool,
    pub sender: String,
    pub caption: String,
    pub quoted_reply: Option<String>,
    pub photo: Option<RemotePhoto>,
    pub document: Option<RemoteDocument>,
    pub reply_photo: Option<RemotePhoto>,
    pub reply_document: Option<RemoteDocument>,
    pub reply_caption: Option<String>,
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
    Prompt { text: String, media: InboundMedia },
    AlbumMember(Box<AlbumMember>),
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

    // Reject bots and users outside the binding's effective whitelist.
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
    let whitelist = effective_whitelist(binding, default_allowed_user_ids);
    if whitelist.is_empty() || !whitelist.contains(&user_id) {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }

    // Extract text + entities (or caption + caption_entities), or allow media-only messages.
    let (raw_text, entities) = if let Some(text) = message["text"].as_str() {
        (text, message["entities"].as_array())
    } else if let Some(caption) = message["caption"].as_str() {
        (caption, message["caption_entities"].as_array())
    } else if [
        "photo",
        "document",
        "voice",
        "video",
        "audio",
        "animation",
        "video_note",
        "sticker",
    ]
    .iter()
    .any(|k| message.get(*k).is_some())
    {
        ("", None)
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

    let media_group_id = message["media_group_id"]
        .as_str()
        .filter(|id| api::opaque(id, 128))
        .map(str::to_owned);
    if message.get("media_group_id").is_some() && media_group_id.is_none() {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }

    let addressed = mentioned || is_reply_to_bot;
    if !addressed && media_group_id.is_none() {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }

    let (msg_photo, msg_doc, msg_voice) = decode_message_media(message, false);
    if media_group_id.is_some()
        && (msg_voice.is_some() || (msg_photo.is_none() && msg_doc.is_none()))
    {
        return Ok(DecodedUpdate {
            update_id,
            inbound: None,
        });
    }

    let (reply_photo, reply_doc, reply_voice, reply_caption) = if reply.is_object()
        && reply.get("forum_topic_created").is_none()
        && reply["chat"]["id"].as_i64().is_none_or(|id| id == chat_id)
    {
        let (rp, rd, rv) = decode_message_media(reply, true);
        let rc = reply["caption"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, MAX_QUOTED_CHARS));
        (rp, rd, rv, rc)
    } else {
        (None, None, None, None)
    };

    let cleaned = strip_byte_spans(raw_text, &strip_spans);
    let trimmed = cleaned.trim();
    let sender = format_sender(from, user_id);
    let quoted = extract_quoted_reply(message);

    let action = if let Some(group_id) = media_group_id {
        InboundAction::AlbumMember(Box::new(AlbumMember {
            media_group_id: group_id,
            addressed,
            sender,
            caption: trimmed.to_owned(),
            quoted_reply: quoted,
            photo: msg_photo,
            document: msg_doc.map(|(doc, _)| doc),
            reply_photo,
            reply_document: reply_doc.map(|(doc, _)| doc),
            reply_caption,
        }))
    } else if msg_photo.is_none()
        && msg_doc.is_none()
        && msg_voice.is_none()
        && is_command(trimmed, "/status")
    {
        InboundAction::Status
    } else if msg_photo.is_none()
        && msg_doc.is_none()
        && msg_voice.is_none()
        && is_command(trimmed, "/help")
    {
        InboundAction::Help
    } else {
        let mut media = InboundMedia::default();
        if let Some(rp) = reply_photo {
            media.photos.push(rp);
        }
        if let Some((rd, label)) = reply_doc {
            media.documents.push(GroupDocument {
                label: label.into(),
                document: rd,
                caption: reply_caption,
            });
        }
        if let Some(rv) = reply_voice {
            media.voices.push(rv);
        }
        if let Some(p) = msg_photo {
            media.photos.push(p);
        }
        if let Some((d, label)) = msg_doc {
            media.documents.push(GroupDocument {
                label: label.into(),
                document: d,
                caption: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
            });
        }
        if let Some(v) = msg_voice {
            media.voices.push(v);
        }
        if trimmed.is_empty() && quoted.is_none() && media.is_empty() {
            return Ok(DecodedUpdate {
                update_id,
                inbound: None,
            });
        }
        let text = format_group_prompt(&sender, trimmed, quoted.as_deref(), !media.is_empty());
        InboundAction::Prompt { text, media }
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

pub(crate) fn format_group_prompt(
    sender: &str,
    trimmed: &str,
    quoted: Option<&str>,
    has_media: bool,
) -> String {
    match (trimmed.is_empty(), quoted) {
        (false, None) => format!("[Telegram {sender}]: {trimmed}"),
        (false, Some(q)) => format!("[Telegram {sender}]: {trimmed}\n\n[Replying to]: {q}"),
        (true, Some(q)) => format!("[Telegram {sender}] (replying to):\n{q}"),
        (true, None) => {
            if has_media {
                format!("[Telegram {sender}]:")
            } else {
                String::new()
            }
        }
    }
}

fn decode_message_media(
    message: &Value,
    is_reply: bool,
) -> (
    Option<RemotePhoto>,
    Option<(RemoteDocument, &'static str)>,
    Option<RemoteVoice>,
) {
    if let Some(voice) = message.get("voice") {
        return (None, None, remote_voice(voice));
    }
    if let Some(photo) = message.get("photo").and_then(Value::as_array) {
        return (pick_largest_photo(photo).and_then(remote_photo), None, None);
    }
    if let Some(doc) = message.get("document").filter(|d| d.is_object()) {
        if matches!(
            doc["mime_type"].as_str(),
            Some("image/jpeg" | "image/png" | "image/webp")
        ) {
            return (remote_photo(doc), None, None);
        }
        let label = if is_reply {
            "Quoted document"
        } else {
            "Current document"
        };
        return (
            None,
            remote_document(doc, None, None).map(|d| (d, label)),
            None,
        );
    }
    if let Some(video) = message.get("video").filter(|v| v.is_object()) {
        let label = if is_reply {
            "Quoted video"
        } else {
            "Current video"
        };
        return (
            None,
            remote_document(video, Some("video.mp4"), Some("video/mp4")).map(|d| (d, label)),
            None,
        );
    }
    if let Some(audio) = message.get("audio").filter(|a| a.is_object()) {
        let label = if is_reply {
            "Quoted audio"
        } else {
            "Current audio"
        };
        return (
            None,
            remote_document(audio, Some("audio.mp3"), Some("audio/mpeg")).map(|d| (d, label)),
            None,
        );
    }
    if let Some(anim) = message.get("animation").filter(|a| a.is_object()) {
        let label = if is_reply {
            "Quoted animation"
        } else {
            "Current animation"
        };
        return (
            None,
            remote_document(anim, Some("animation.mp4"), Some("video/mp4")).map(|d| (d, label)),
            None,
        );
    }
    if let Some(note) = message.get("video_note").filter(|v| v.is_object()) {
        let label = if is_reply {
            "Quoted video note"
        } else {
            "Current video note"
        };
        return (
            None,
            remote_document(note, Some("video-note.mp4"), Some("video/mp4")).map(|d| (d, label)),
            None,
        );
    }
    if let Some(sticker) = message.get("sticker").filter(|s| s.is_object()) {
        let is_video = sticker["is_video"].as_bool() == Some(true);
        let is_animated = sticker["is_animated"].as_bool() == Some(true);
        if !is_video && !is_animated {
            return (remote_photo(sticker), None, None);
        }
        let (default_name, default_mime) = if is_video {
            ("sticker.webm", "video/webm")
        } else {
            ("sticker.tgs", "application/x-tgsticker")
        };
        let label = if is_reply {
            "Quoted sticker"
        } else {
            "Current sticker"
        };
        return (
            None,
            remote_document(sticker, Some(default_name), Some(default_mime)).map(|d| (d, label)),
            None,
        );
    }
    (None, None, None)
}

fn remote_photo(file: &Value) -> Option<RemotePhoto> {
    let (id, unique_id, size) = file_reference(file, MAX_IMAGE_BYTES)?;
    Some(RemotePhoto {
        id: id.to_owned(),
        unique_id: unique_id.to_owned(),
        size,
    })
}

fn remote_document(
    file: &Value,
    default_name: Option<&str>,
    default_mime: Option<&str>,
) -> Option<RemoteDocument> {
    let (id, unique_id, size) = file_reference(file, MAX_DOCUMENT_BYTES)?;
    let metadata = |key| match file.get(key) {
        Some(value) => value.as_str().map(|value| Some(value.to_owned())),
        None => Some(None),
    };
    Some(RemoteDocument {
        id: id.to_owned(),
        unique_id: unique_id.to_owned(),
        size,
        file_name: metadata("file_name")?.or_else(|| default_name.map(str::to_owned)),
        mime_type: metadata("mime_type")?.or_else(|| default_mime.map(str::to_owned)),
        kept: false,
        video: false,
    })
}

fn remote_voice(file: &Value) -> Option<RemoteVoice> {
    let duration = file["duration"]
        .as_u64()
        .filter(|duration| *duration > 0 && *duration <= u64::from(u32::MAX))?;
    let (id, unique_id, size) = file_reference(file, MAX_VOICE_REFERENCE)?;
    Some(RemoteVoice {
        id: id.to_owned(),
        unique_id: unique_id.to_owned(),
        size,
        duration: duration as u32,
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

/// Sends a single photo via `sendPhoto` and tracks its `message_id`.
pub fn send_photo(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    image: &Image,
) -> Result<Option<i64>> {
    let filename = format!("image.{}", image.extension());
    let response = bot.send_photo_bytes_reply(
        chat_id,
        thread_id,
        reply_to_message_id,
        false,
        None,
        &filename,
        image.mime(),
        image.bytes(),
    )?;
    let msg_id = response["message_id"].as_i64().filter(|id| *id > 0);
    if let Some(id) = msg_id {
        tracker.record(chat_id, id);
    }
    Ok(msg_id)
}

/// Sends 2..=10 photos as an album via `sendMediaGroup` and tracks all returned `message_id`s.
pub fn send_media_group(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    images: &[Image],
) -> Result<Vec<i64>> {
    let filenames: Vec<String> = images
        .iter()
        .enumerate()
        .map(|(i, img)| format!("image-{i}.{}", img.extension()))
        .collect();
    let items: Vec<MediaGroupPhoto<'_>> = images
        .iter()
        .zip(&filenames)
        .map(|(img, name)| MediaGroupPhoto {
            filename: name,
            mime: img.mime(),
            bytes: img.bytes(),
        })
        .collect();
    let response = bot.send_media_group_photos(
        chat_id,
        thread_id,
        reply_to_message_id,
        false,
        &items,
        Instant::now() + FILE_TIMEOUT,
    )?;
    let mut ids = Vec::new();
    if let Some(messages) = response.as_array() {
        for msg in messages {
            if let Some(id) = msg["message_id"].as_i64().filter(|id| *id > 0) {
                tracker.record(chat_id, id);
                ids.push(id);
            }
        }
    }
    Ok(ids)
}

/// Sends a document via `sendDocument` and tracks its `message_id`.
#[allow(clippy::too_many_arguments)]
pub fn send_document(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    disable_content_type_detection: bool,
    caption: Option<&str>,
    filename: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<Option<i64>> {
    let response = bot.send_document_bytes_reply(
        chat_id,
        thread_id,
        reply_to_message_id,
        false,
        disable_content_type_detection,
        caption,
        filename,
        mime,
        bytes,
        Instant::now() + FILE_TIMEOUT,
    )?;
    let msg_id = response["message_id"].as_i64().filter(|id| *id > 0);
    if let Some(id) = msg_id {
        tracker.record(chat_id, id);
    }
    Ok(msg_id)
}

/// Sends a video via `sendVideo` and tracks its `message_id`.
#[allow(clippy::too_many_arguments)]
pub fn send_video(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    caption: Option<&str>,
    filename: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<Option<i64>> {
    let response = bot.send_video_bytes_reply(
        chat_id,
        thread_id,
        reply_to_message_id,
        false,
        caption,
        filename,
        mime,
        bytes,
        Instant::now() + FILE_TIMEOUT,
    )?;
    let msg_id = response["message_id"].as_i64().filter(|id| *id > 0);
    if let Some(id) = msg_id {
        tracker.record(chat_id, id);
    }
    Ok(msg_id)
}

/// Sends an audio file via `sendAudio` and tracks its `message_id`.
#[allow(clippy::too_many_arguments)]
pub fn send_audio(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    caption: Option<&str>,
    filename: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<Option<i64>> {
    let response = bot.send_audio_bytes_reply(
        chat_id,
        thread_id,
        reply_to_message_id,
        false,
        caption,
        filename,
        mime,
        bytes,
        Instant::now() + FILE_TIMEOUT,
    )?;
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
            decode_update(&u, &bot, find, &[], &tracker)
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
            decode_update(&u, &bot, find, &[], &tracker)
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
            decode_update(&u, &bot, find, &[42], &tracker)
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
            decode_update(&u, &bot, |_| Some(&b_empty), &[], &tracker)
                .unwrap()
                .inbound
                .is_none()
        );

        // Unmentioned non-reply message
        let u = group_msg(-1001, 42, "just chatting", json!([]));
        assert!(
            decode_update(&u, &bot, find, &[], &tracker)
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
            decode_update(&u, &bot, find, &[], &tracker)
                .unwrap()
                .inbound
                .is_none()
        );
    }

    #[test]
    fn forum_supergroup_topics_preserve_thread_id_for_mentions_and_bot_replies() {
        let bot = bot_identity();
        let b = binding(-1001, vec![888]);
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
        let inbound = decode_update(&mention_in_topic, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        assert_eq!(inbound.thread_id, Some(77));
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: status?".into(),
                media: InboundMedia::default(),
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
            decode_update(&plain_in_topic, &bot, find, &[], &tracker)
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
        let inbound = decode_update(&reply_in_topic, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        assert_eq!(inbound.thread_id, Some(77));
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: follow up\n\n[Replying to]: Previous bot reply".into(),
                media: InboundMedia::default(),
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
        let decoded = decode_update(&u, &bot, find, &[42], &tracker).unwrap();
        let inbound = decoded.inbound.unwrap();
        assert_eq!(
            inbound.action,
            InboundAction::Prompt {
                text: "[Telegram @alice]: 🚀 check status".into(),
                media: InboundMedia::default(),
            }
        );

        // /status@my_group_bot local command
        let u = group_msg(
            -1001,
            42,
            "/status@my_group_bot",
            json!([{"type": "bot_command", "offset": 0, "length": 20}]),
        );
        let inbound = decode_update(&u, &bot, find, &[42], &tracker)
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
            decode_update(&u, &bot, find, &[42], &tracker)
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
        let inbound = decode_update(&u, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { text, .. } => {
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

    #[test]
    fn decode_media_photos_documents_voice_replies_and_albums() {
        let bot = bot_identity();
        let b = binding(-1001, vec![42]);
        let tracker = BotMessageTracker::default();
        let find = |cid| (cid == b.chat_id).then_some(&b);

        // 1. Photo with @bot caption picks largest PhotoSize.
        let photo_caption = json!({
            "update_id": 300,
            "message": {
                "message_id": 201,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000000,
                "photo": [
                    {"file_id": "small", "file_unique_id": "u-small", "width": 90, "height": 90, "file_size": 100},
                    {"file_id": "large", "file_unique_id": "u-large", "width": 1280, "height": 720, "file_size": 50000},
                    {"file_id": "med", "file_unique_id": "u-med", "width": 320, "height": 180, "file_size": 5000}
                ],
                "caption": "@my_group_bot дай ми стил кавър",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        let inbound = decode_update(&photo_caption, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { text, media } => {
                assert_eq!(text, "[Telegram @alice]: дай ми стил кавър");
                assert_eq!(media.photos.len(), 1);
                assert_eq!(media.photos[0].id, "large");
                assert_eq!(media.photos[0].unique_id, "u-large");
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        // 2. Image document (image/png) treated as photo; PDF treated as document.
        let img_doc = json!({
            "update_id": 301,
            "message": {
                "message_id": 202,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000001,
                "document": {"file_id": "doc-img", "file_unique_id": "u-doc-img", "mime_type": "image/png", "file_name": "car.png", "file_size": 1234},
                "caption": "@my_group_bot check",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        let inbound = decode_update(&img_doc, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { media, .. } => {
                assert_eq!(media.photos.len(), 1);
                assert_eq!(media.photos[0].id, "doc-img");
                assert!(media.documents.is_empty());
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        let pdf_doc = json!({
            "update_id": 302,
            "message": {
                "message_id": 203,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000002,
                "document": {"file_id": "doc-pdf", "file_unique_id": "u-doc-pdf", "mime_type": "application/pdf", "file_name": "spec.pdf", "file_size": 2048},
                "caption": "@my_group_bot read",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        let inbound = decode_update(&pdf_doc, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { media, .. } => {
                assert!(media.photos.is_empty());
                assert_eq!(media.documents.len(), 1);
                assert_eq!(media.documents[0].document.id, "doc-pdf");
                assert_eq!(
                    media.documents[0].document.file_name.as_deref(),
                    Some("spec.pdf")
                );
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        // 3. Voice note in a reply to the bot (no caption).
        let voice_reply = json!({
            "update_id": 303,
            "message": {
                "message_id": 204,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000003,
                "reply_to_message": {
                    "message_id": 100,
                    "from": {"id": bot.id, "is_bot": true},
                    "chat": {"id": -1001, "type": "supergroup"},
                    "text": "How can I help?"
                },
                "voice": {"file_id": "voice-1", "file_unique_id": "u-voice-1", "duration": 7, "mime_type": "audio/ogg", "file_size": 4096}
            }
        });
        let inbound = decode_update(&voice_reply, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { media, .. } => {
                assert_eq!(media.voices.len(), 1);
                assert_eq!(media.voices[0].id, "voice-1");
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        // 4. Mentioning @bot while replying to another user's photo includes the replied-to photo.
        let reply_to_photo = json!({
            "update_id": 304,
            "message": {
                "message_id": 205,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000004,
                "reply_to_message": {
                    "message_id": 150,
                    "from": {"id": 99, "is_bot": false},
                    "chat": {"id": -1001, "type": "supergroup"},
                    "photo": [
                        {"file_id": "replied-photo", "file_unique_id": "u-replied", "width": 800, "height": 600, "file_size": 12000}
                    ],
                    "caption": "car pic"
                },
                "text": "@my_group_bot make a cover",
                "entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        let inbound = decode_update(&reply_to_photo, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap();
        match inbound.action {
            InboundAction::Prompt { text, media } => {
                assert_eq!(
                    text,
                    "[Telegram @alice]: make a cover\n\n[Replying to]: car pic"
                );
                assert_eq!(media.photos.len(), 1);
                assert_eq!(media.photos[0].id, "replied-photo");
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        // 5. Album members: addressed first member + unaddressed second member.
        let album_1 = json!({
            "update_id": 305,
            "message": {
                "message_id": 206,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000005,
                "media_group_id": "grp-99",
                "photo": [{"file_id": "p1", "file_unique_id": "up1", "width": 100, "height": 100}],
                "caption": "@my_group_bot compare these",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        let album_2 = json!({
            "update_id": 306,
            "message": {
                "message_id": 207,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000005,
                "media_group_id": "grp-99",
                "photo": [{"file_id": "p2", "file_unique_id": "up2", "width": 100, "height": 100}]
            }
        });
        match decode_update(&album_1, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap()
            .action
        {
            InboundAction::AlbumMember(m) => {
                assert!(m.addressed);
                assert_eq!(m.media_group_id, "grp-99");
                assert_eq!(m.caption, "compare these");
                assert_eq!(m.photo.unwrap().id, "p1");
            }
            other => panic!("expected AlbumMember, got {other:?}"),
        }
        match decode_update(&album_2, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap()
            .action
        {
            InboundAction::AlbumMember(m) => {
                assert!(!m.addressed);
                assert_eq!(m.media_group_id, "grp-99");
                assert_eq!(m.photo.unwrap().id, "p2");
            }
            other => panic!("expected AlbumMember, got {other:?}"),
        }

        // 6. Video, audio, animation, video_note, and replied-to video/voice/document.
        let video_msg = json!({
            "update_id": 307,
            "message": {
                "message_id": 208,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000006,
                "video": {"file_id": "vid-1", "file_unique_id": "u-vid-1", "width": 640, "height": 480, "duration": 10, "mime_type": "video/mp4", "file_name": "clip.mp4", "file_size": 10240},
                "caption": "@my_group_bot trim",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        match decode_update(&video_msg, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap()
            .action
        {
            InboundAction::Prompt { media, .. } => {
                assert_eq!(media.documents.len(), 1);
                assert_eq!(media.documents[0].label, "Current video");
                assert_eq!(media.documents[0].document.id, "vid-1");
                assert_eq!(
                    media.documents[0].document.file_name.as_deref(),
                    Some("clip.mp4")
                );
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        let audio_msg = json!({
            "update_id": 308,
            "message": {
                "message_id": 209,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000007,
                "audio": {"file_id": "aud-1", "file_unique_id": "u-aud-1", "duration": 30, "mime_type": "audio/mpeg", "file_name": "track.mp3", "file_size": 8192},
                "caption": "@my_group_bot transcribe",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        match decode_update(&audio_msg, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap()
            .action
        {
            InboundAction::Prompt { media, .. } => {
                assert_eq!(media.documents.len(), 1);
                assert_eq!(media.documents[0].label, "Current audio");
                assert_eq!(media.documents[0].document.id, "aud-1");
            }
            other => panic!("expected Prompt, got {other:?}"),
        }

        let reply_to_video_and_anim = json!({
            "update_id": 309,
            "message": {
                "message_id": 210,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000008,
                "reply_to_message": {
                    "message_id": 151,
                    "from": {"id": 99, "is_bot": false},
                    "chat": {"id": -1001, "type": "supergroup"},
                    "video_note": {"file_id": "vn-1", "file_unique_id": "u-vn-1", "length": 240, "duration": 5, "file_size": 4096}
                },
                "animation": {"file_id": "anim-1", "file_unique_id": "u-anim-1", "width": 320, "height": 240, "duration": 2, "file_size": 2048},
                "caption": "@my_group_bot compare",
                "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
            }
        });
        match decode_update(&reply_to_video_and_anim, &bot, find, &[], &tracker)
            .unwrap()
            .inbound
            .unwrap()
            .action
        {
            InboundAction::Prompt { media, .. } => {
                assert_eq!(media.documents.len(), 2);
                assert_eq!(media.documents[0].label, "Quoted video note");
                assert_eq!(media.documents[0].document.id, "vn-1");
                assert_eq!(media.documents[1].label, "Current animation");
                assert_eq!(media.documents[1].document.id, "anim-1");
            }
            other => panic!("expected Prompt, got {other:?}"),
        }
    }

    #[test]
    fn outbound_send_photo_media_group_and_document_track_ids() {
        const TEST_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0xfc, 0xff, 0x1f, 0x00, 0x03, 0x03, 0x02, 0x00, 0xee, 0xa3, 0x45, 0x99,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let token = format!("123:{}", "a".repeat(35));
        let (base, rx) = spawn_scripted_http(vec![
            (
                200,
                json!({"ok": true, "result": {"message_id": 801, "chat": {"id": -1001}}}),
            ),
            (
                200,
                json!({"ok": true, "result": [
                    {"message_id": 802, "chat": {"id": -1001}},
                    {"message_id": 803, "chat": {"id": -1001}}
                ]}),
            ),
            (
                200,
                json!({"ok": true, "result": {"message_id": 804, "chat": {"id": -1001}}}),
            ),
            (
                200,
                json!({"ok": true, "result": {"message_id": 805, "chat": {"id": -1001}}}),
            ),
            (
                200,
                json!({"ok": true, "result": {"message_id": 806, "chat": {"id": -1001}}}),
            ),
        ]);
        let bot = BotClient::for_test(&token, &base, Arc::new(AtomicBool::new(false))).unwrap();
        let mut tracker = BotMessageTracker::default();
        let img = Image::from_bytes(TEST_PNG.to_vec()).unwrap();
        let img2 = Image::from_bytes(TEST_PNG.to_vec()).unwrap();

        let id1 = send_photo(&bot, &mut tracker, -1001, Some(77), Some(55), &img).unwrap();
        assert_eq!(id1, Some(801));
        let ids =
            send_media_group(&bot, &mut tracker, -1001, Some(77), Some(55), &[img, img2]).unwrap();
        assert_eq!(ids, vec![802, 803]);
        let id4 = send_document(
            &bot,
            &mut tracker,
            -1001,
            Some(77),
            Some(55),
            false,
            Some("report"),
            "report.pdf",
            "application/pdf",
            b"%PDF-1.4\n",
        )
        .unwrap();
        assert_eq!(id4, Some(804));
        let id5 = send_video(
            &bot,
            &mut tracker,
            -1001,
            Some(77),
            Some(55),
            Some("clip"),
            "clip.mp4",
            "video/mp4",
            b"\x00\x00\x00\x18ftypmp42",
        )
        .unwrap();
        assert_eq!(id5, Some(805));
        let id6 = send_audio(
            &bot,
            &mut tracker,
            -1001,
            Some(77),
            Some(55),
            Some("track"),
            "track.mp3",
            "audio/mpeg",
            b"ID3",
        )
        .unwrap();
        assert_eq!(id6, Some(806));

        assert!(tracker.contains(-1001, 801));
        assert!(tracker.contains(-1001, 802));
        assert!(tracker.contains(-1001, 803));
        assert!(tracker.contains(-1001, 804));
        assert!(tracker.contains(-1001, 805));
        assert!(tracker.contains(-1001, 806));

        let (p1, _) = rx.recv().unwrap();
        assert!(p1.ends_with("/sendPhoto"));
        let (p2, _) = rx.recv().unwrap();
        assert!(p2.ends_with("/sendMediaGroup"));
        let (p3, _) = rx.recv().unwrap();
        assert!(p3.ends_with("/sendDocument"));
        let (p4, _) = rx.recv().unwrap();
        assert!(p4.ends_with("/sendVideo"));
        let (p5, _) = rx.recv().unwrap();
        assert!(p5.ends_with("/sendAudio"));
    }
}
