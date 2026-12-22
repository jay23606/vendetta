//! Inbound update filtering and outbound Bot API messaging for `telegram-group`.

mod decode;
#[cfg(test)]
mod tests;

pub use decode::decode_update;
pub(crate) use decode::format_group_prompt;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    time::Instant,
};
use vendetta_media::{Image, RemoteDocument, RemotePhoto, RemoteVoice};
#[cfg(test)]
use vendetta_telegram_bot::render::render_markdown_default;
use vendetta_telegram_bot::{
    api::{self, BotClient, FILE_TIMEOUT, UploadMedia},
    render::Chunk,
};

/// Maximum characters kept from a quoted `reply_to_message` in memory.
pub const MAX_QUOTED_CHARS: usize = 2000;
const MAX_RECENT_MESSAGES: usize = 256;

/// The newest message ids of a kind per chat: ids only, never what the messages say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecentMessages {
    per_chat: BTreeMap<i64, VecDeque<i64>>,
}

impl RecentMessages {
    pub fn record(&mut self, chat_id: i64, message_id: i64) {
        if message_id <= 0 {
            return;
        }
        let ids = self.per_chat.entry(chat_id).or_default();
        if ids.contains(&message_id) {
            return;
        }
        if ids.len() >= MAX_RECENT_MESSAGES {
            ids.pop_front();
        }
        ids.push_back(message_id);
    }

    pub fn contains(&self, chat_id: i64, message_id: i64) -> bool {
        self.per_chat
            .get(&chat_id)
            .is_some_and(|ids| ids.contains(&message_id))
    }

    pub fn is_empty(&self) -> bool {
        self.per_chat.is_empty()
    }

    /// Forgets the chats `keep` refuses.
    pub fn retain_chats(&mut self, keep: impl Fn(i64) -> bool) {
        self.per_chat.retain(|chat_id, _| keep(*chat_id));
    }
}

/// The messages a reply may answer to reach the agent without a mention.
#[derive(Clone, Copy)]
pub struct KnownMessages<'a> {
    /// The bot's own, for a reply whose `reply_to_message.from` is absent or stripped.
    pub bot: &'a RecentMessages,
    /// People's messages that were addressed to the bot.
    pub addressed: &'a RecentMessages,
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

/// Target chat, optional forum topic, and reply anchor for an outbound Bot API send.
#[derive(Clone, Copy)]
pub struct ReplyTarget {
    pub chat_id: i64,
    pub thread_id: Option<i64>,
    pub reply_to_message_id: Option<i64>,
}

/// Binary file payload and metadata for `sendDocument`, `sendVideo`, and `sendAudio`.
pub struct OutboundFile<'a> {
    pub caption: Option<&'a str>,
    pub filename: &'a str,
    pub mime: &'a str,
    pub bytes: &'a [u8],
}

/// Calls `getUpdates` with an explicit long-poll deadline covering `timeout_secs`.
pub fn get_updates_long_poll(
    bot: &BotClient,
    offset: Option<i64>,
    timeout_secs: u64,
) -> Result<Vec<Value>> {
    bot.get_updates_long_poll(offset, timeout_secs, 100, &["message"])
}

fn record_message_id(tracker: &mut RecentMessages, chat_id: i64, response: &Value) -> Option<i64> {
    let msg_id = api::response_message_id(response);
    if let Some(id) = msg_id {
        tracker.record(chat_id, id);
    }
    msg_id
}

/// Sends a Markdown message rendered into `<= 4000` UTF-16 unit chunks, falling
/// back to plain text if Telegram refuses entity formatting.
#[cfg(test)]
pub fn send_markdown_reply(
    bot: &BotClient,
    tracker: &mut RecentMessages,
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
    tracker: &mut RecentMessages,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    chunk: &Chunk,
) -> Result<Option<i64>> {
    if chunk.text.trim().is_empty() {
        return Ok(None);
    }
    let response = bot.send_chunk(chat_id, thread_id, reply_to_message_id, false, chunk, true)?;
    Ok(record_message_id(tracker, chat_id, &response))
}

/// Sends a single photo via `sendPhoto` and tracks its `message_id`.
pub fn send_photo(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    image: &Image,
) -> Result<Option<i64>> {
    let filename = format!("image.{}", image.extension());
    let response = bot.send_photo_bytes(UploadMedia {
        chat_id,
        thread_id,
        reply_to_message_id,
        disable_notification: false,
        disable_content_type_detection: false,
        caption: None,
        filename: &filename,
        mime: image.mime(),
        bytes: image.bytes(),
    })?;
    Ok(record_message_id(tracker, chat_id, &response))
}

/// Sends 2..=10 photos as an album via `sendMediaGroup` and tracks all returned `message_id`s.
pub fn send_media_group(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    images: &[Image],
) -> Result<Vec<i64>> {
    let response = bot.send_media_group_images(
        chat_id,
        thread_id,
        reply_to_message_id,
        false,
        images,
        Instant::now() + FILE_TIMEOUT,
    )?;
    let mut ids = Vec::new();
    if let Some(messages) = response.as_array() {
        for msg in messages {
            if let Some(id) = record_message_id(tracker, chat_id, msg) {
                ids.push(id);
            }
        }
    }
    Ok(ids)
}

fn outbound_upload<'a>(
    target: ReplyTarget,
    disable_content_type_detection: bool,
    file: OutboundFile<'a>,
) -> UploadMedia<'a> {
    UploadMedia {
        chat_id: target.chat_id,
        thread_id: target.thread_id,
        reply_to_message_id: target.reply_to_message_id,
        disable_notification: false,
        disable_content_type_detection,
        caption: file.caption,
        filename: file.filename,
        mime: file.mime,
        bytes: file.bytes,
    }
}

/// Sends a document via `sendDocument` and tracks its `message_id`.
pub fn send_document(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    target: ReplyTarget,
    disable_content_type_detection: bool,
    file: OutboundFile<'_>,
) -> Result<Option<i64>> {
    let response = bot.send_document_bytes(
        outbound_upload(target, disable_content_type_detection, file),
        Instant::now() + FILE_TIMEOUT,
    )?;
    Ok(record_message_id(tracker, target.chat_id, &response))
}

/// Sends a video via `sendVideo` and tracks its `message_id`.
pub fn send_video(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    target: ReplyTarget,
    file: OutboundFile<'_>,
) -> Result<Option<i64>> {
    let response = bot.send_video_bytes(
        outbound_upload(target, false, file),
        Instant::now() + FILE_TIMEOUT,
    )?;
    Ok(record_message_id(tracker, target.chat_id, &response))
}

/// Sends an audio file via `sendAudio` and tracks its `message_id`.
pub fn send_audio(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    target: ReplyTarget,
    file: OutboundFile<'_>,
) -> Result<Option<i64>> {
    let response = bot.send_audio_bytes(
        outbound_upload(target, false, file),
        Instant::now() + FILE_TIMEOUT,
    )?;
    Ok(record_message_id(tracker, target.chat_id, &response))
}

#[cfg(test)]
fn send_chunks(
    bot: &BotClient,
    tracker: &mut RecentMessages,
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
