//! Inbound Bot API update filtering, mention stripping, and media/quote decoding.

use super::{
    AlbumMember, DecodedUpdate, GroupDocument, InboundAction, InboundMedia, InboundMessage,
    KnownMessages, MAX_QUOTED_CHARS, RecentMessages,
};
use crate::config::{GroupBinding, effective_whitelist};
use anyhow::Result;
use serde_json::Value;
use vendetta_media::{RemoteDocument, RemotePhoto, RemoteVoice};
use vendetta_telegram_bot::api::{
    self, BotIdentity, pick_largest_photo, remote_document, remote_photo, remote_voice,
    valid_username,
};

/// Decodes a single Bot API `Update`. Always returns `update_id` when valid so
/// the polling cursor advances past ignored updates.
pub fn decode_update<'a, F>(
    update: &Value,
    bot: &BotIdentity,
    find_binding: F,
    default_allowed_user_ids: &[i64],
    known: KnownMessages<'_>,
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
    let (raw_text, entities) = if let Some(text) = text_and_entities(message) {
        text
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
    let has_reply = reply.is_object()
        && reply.get("forum_topic_created").is_none()
        && reply["chat"]["id"].as_i64().is_none_or(|id| id == chat_id);
    let reply_in = |ids: &RecentMessages| {
        reply["message_id"]
            .as_i64()
            .is_some_and(|id| ids.contains(chat_id, id))
    };
    let is_reply_to_bot =
        has_reply && (reply["from"]["id"].as_i64() == Some(bot.id) || reply_in(known.bot));
    // A reply to one's own message that was addressed to the bot goes on with it. Telegram gives
    // that message's mention, but not what it replied to in turn: its id was kept.
    let is_follow_up = has_reply
        && reply["from"]["id"].as_i64() == Some(user_id)
        && (reply_in(known.addressed)
            || text_and_entities(reply).is_some_and(|(text, entities)| {
                find_bot_mentions(text, entities, bot.username.as_deref()).0
            }));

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

    let addressed = mentioned || is_reply_to_bot || is_follow_up;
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

    let (reply_photo, reply_doc, reply_voice, reply_caption) = if has_reply {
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

/// A message's text, or its media's caption, with the entities in it.
fn text_and_entities(message: &Value) -> Option<(&str, Option<&Vec<Value>>)> {
    let part =
        |text: &str, entities: &str| Some((message[text].as_str()?, message[entities].as_array()));
    part("text", "entities").or_else(|| part("caption", "caption_entities"))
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
