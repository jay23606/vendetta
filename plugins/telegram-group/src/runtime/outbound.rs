//! Outbound Telegram message queue, media attachment extraction, and rate-limited delivery.

use crate::telegram_io::{
    OutboundFile, RecentMessages, ReplyTarget, send_audio, send_chunk, send_document,
    send_media_group, send_photo, send_video,
};
use anyhow::Result;
use std::{
    collections::{BTreeSet, HashSet, VecDeque},
    path::Path,
    time::{Duration, Instant},
};
use vendetta_media::Image;
use vendetta_protocol_rt::Heartbeat;
use vendetta_telegram_bot::{
    api::{self, BotClient, MAX_REPLY_FILE_BYTES},
    render::{Chunk, MAX_UNITS, render_plain},
};

pub(super) struct PendingSend {
    pub(super) chat_id: i64,
    pub(super) thread_id: Option<i64>,
    pub(super) reply_to_message_id: Option<i64>,
    pub(super) payload: OutboundPayload,
    pub(super) next_attempt_at: Instant,
}

pub(super) enum OutboundPayload {
    Chunk(Chunk),
    Photo(Image),
    MediaGroup(Vec<Image>),
    Video {
        bytes: Vec<u8>,
        name: String,
        mime: String,
        caption: Option<String>,
    },
    Audio {
        bytes: Vec<u8>,
        name: String,
        mime: String,
        caption: Option<String>,
    },
    Document {
        bytes: Vec<u8>,
        name: String,
        mime: String,
        caption: Option<String>,
        disable_content_type_detection: bool,
    },
}

pub(super) fn enqueue_plain(
    queue: &mut VecDeque<PendingSend>,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    text: &str,
) {
    let chunks = render_plain(text, MAX_UNITS);
    enqueue_chunks(queue, chat_id, thread_id, reply_to_message_id, chunks);
}

pub(super) fn enqueue_chunks(
    queue: &mut VecDeque<PendingSend>,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    chunks: Vec<Chunk>,
) {
    let now = Instant::now();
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
        queue.push_back(PendingSend {
            chat_id,
            thread_id,
            reply_to_message_id: rid,
            payload: OutboundPayload::Chunk(chunk),
            next_attempt_at: now,
        });
    }
}

/// Extracts local images, videos, audio, and files linked in `body` (per the
/// `vendetta` skill's Markdown rules) and enqueues them for Telegram delivery.
/// For sandboxed agents (`is_sandboxed`), host files are never read; if the reply
/// links local media, a short notice is enqueued instead.
pub(super) fn enqueue_reply_media(
    queue: &mut VecDeque<PendingSend>,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    body: &str,
    agent_cwd: &Path,
    is_sandboxed: bool,
) -> bool {
    use vendetta_media::video::{Linked, MAX_AUDIO, MAX_VIDEOS};
    if is_sandboxed {
        let has_image = vendetta_media::image_references(body).is_ok_and(|refs| {
            refs.iter().any(|t| {
                matches!(
                    vendetta_media::image_reference_path(t),
                    Ok(Some((false, _)))
                )
            })
        });
        let has_media = vendetta_media::video::media_references(body)
            .iter()
            .any(|r| vendetta_media::video::media_reference_path(&r.target).is_some());
        if has_image || has_media {
            enqueue_plain(
                queue,
                chat_id,
                thread_id,
                reply_to_message_id,
                "Linked files stay in the project sandbox and were not attached.",
            );
            return true;
        }
        return false;
    }
    let now = Instant::now();
    let mut enqueued = false;
    let mut unreadable_notes: Vec<String> = Vec::new();

    let resolve = |path: std::path::PathBuf| -> Option<std::path::PathBuf> {
        if path.is_absolute() {
            Some(vendetta_media::video::normalize_path(&path))
        } else if agent_cwd.is_absolute() {
            Some(vendetta_media::video::normalize_path(&agent_cwd.join(path)))
        } else {
            None
        }
    };

    // 1. Images (`![alt](path)` or `[label](image.png)`).
    if let Ok(image_refs) = vendetta_media::image_references(body)
        && image_refs.len() <= 10
    {
        let mut seen_images = HashSet::new();
        let mut photo_images = Vec::new();
        let mut doc_images = Vec::new();
        for target in image_refs {
            let Ok(Some((false, path))) = vendetta_media::image_reference_path(&target) else {
                continue;
            };
            let Some(resolved) = resolve(path) else {
                continue;
            };
            if !seen_images.insert(resolved.clone()) {
                continue;
            }
            let image = match Image::read(&resolved) {
                Ok(img) => img,
                Err(err) => {
                    eprintln!(
                        "vendetta-telegram-group: skip unreadable reply image {}: {err:#}",
                        resolved.display()
                    );
                    let not_found = err.chain().any(|c| {
                        c.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    });
                    unreadable_notes.push(unreadable_attachment_note(&resolved, not_found));
                    continue;
                }
            };
            let converted = match image.webp_photo() {
                Ok(conv) => conv,
                Err(err) => {
                    eprintln!(
                        "vendetta-telegram-group: skip invalid webp reply image {}: {err:#}",
                        resolved.display()
                    );
                    continue;
                }
            };
            let final_img = converted.unwrap_or(image);
            if final_img.photo_compatible() {
                photo_images.push(final_img);
            } else {
                doc_images.push(final_img);
            }
        }
        if photo_images.len() == 1 {
            queue.push_back(PendingSend {
                chat_id,
                thread_id,
                reply_to_message_id,
                payload: OutboundPayload::Photo(photo_images.pop().unwrap()),
                next_attempt_at: now,
            });
            enqueued = true;
        } else if photo_images.len() >= 2 {
            queue.push_back(PendingSend {
                chat_id,
                thread_id,
                reply_to_message_id,
                payload: OutboundPayload::MediaGroup(photo_images),
                next_attempt_at: now,
            });
            enqueued = true;
        }
        for img in doc_images {
            let name = format!("image.{}", img.extension());
            let mime = img.mime().to_owned();
            let bytes = img.bytes().to_vec();
            queue.push_back(PendingSend {
                chat_id,
                thread_id,
                reply_to_message_id,
                payload: OutboundPayload::Document {
                    bytes,
                    name,
                    mime,
                    caption: None,
                    disable_content_type_detection: true,
                },
                next_attempt_at: now,
            });
            enqueued = true;
        }
    }

    // 2. Videos, audio, subtitles, and files (`[label](path)`).
    let mut seen_media = HashSet::new();
    let media_refs: Vec<(Linked, std::path::PathBuf, String)> =
        vendetta_media::video::media_references(body)
            .into_iter()
            .filter_map(|reference| {
                let (kind, path) = vendetta_media::video::media_reference_path(&reference.target)?;
                let resolved = resolve(path)?;
                if !seen_media.insert((kind, resolved.clone())) {
                    return None;
                }
                Some((kind, resolved, reference.label))
            })
            .collect();

    let count_kind = |target: Linked| {
        media_refs
            .iter()
            .filter(|(kind, _, _)| *kind == target)
            .count()
    };
    let over_videos = count_kind(Linked::Video) > MAX_VIDEOS;
    let over_audio = count_kind(Linked::Audio) > MAX_AUDIO;
    let over_subtitles = count_kind(Linked::Subtitles) > vendetta_media::subtitles::MAX_LINKS;
    let over_files = count_kind(Linked::File) > vendetta_media::file::MAX_FILES;

    for (kind, path, label) in media_refs {
        if (kind == Linked::Video && over_videos)
            || (kind == Linked::Audio && over_audio)
            || (kind == Linked::Subtitles && over_subtitles)
            || (kind == Linked::File && over_files)
        {
            continue;
        }
        let (bytes, mime) = match read_reply_media_file(kind, &path) {
            Ok(data) => data,
            Err(err) => {
                eprintln!(
                    "vendetta-telegram-group: skip unreadable reply file {}: {err}",
                    path.display()
                );
                let not_found = std::fs::symlink_metadata(&path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                unreadable_notes.push(unreadable_attachment_note(&path, not_found));
                continue;
            }
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && n.len() <= 255 && !n.chars().any(char::is_control))
            .unwrap_or("attachment")
            .to_owned();
        let caption = Some(label).filter(|l| {
            !l.is_empty()
                && *l != name
                && l.encode_utf16().count() <= 1024
                && !l.chars().any(char::is_control)
        });
        let payload = match kind {
            Linked::Video => OutboundPayload::Video {
                bytes,
                name,
                mime: mime.to_owned(),
                caption,
            },
            Linked::Audio => OutboundPayload::Audio {
                bytes,
                name,
                mime: mime.to_owned(),
                caption,
            },
            Linked::File | Linked::Subtitles => OutboundPayload::Document {
                bytes,
                name,
                mime: mime.to_owned(),
                caption,
                disable_content_type_detection: false,
            },
        };
        queue.push_back(PendingSend {
            chat_id,
            thread_id,
            reply_to_message_id,
            payload,
            next_attempt_at: now,
        });
        enqueued = true;
    }

    if !unreadable_notes.is_empty() {
        enqueue_plain(
            queue,
            chat_id,
            thread_id,
            reply_to_message_id,
            &unreadable_notes.join("\n"),
        );
        enqueued = true;
    }

    enqueued
}

fn unreadable_attachment_note(path: &Path, not_found: bool) -> String {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.chars().any(char::is_control))
        .unwrap_or("file");
    let reason = if not_found {
        "file not found"
    } else {
        "unreadable file"
    };
    format!("Couldn't attach {name}: {reason}")
}

pub(super) fn read_reply_media_file(
    kind: vendetta_media::video::Linked,
    path: &Path,
) -> std::result::Result<(Vec<u8>, &'static str), vendetta_media::video::Refusal> {
    use std::io::Read;
    use vendetta_media::video::{Linked, Refusal};
    if kind == Linked::File {
        return vendetta_media::file::read(path, MAX_REPLY_FILE_BYTES);
    }
    let (mut file, metadata) =
        vendetta_media::video::open_within(path, MAX_REPLY_FILE_BYTES, Refusal::TooLargeHere)?;
    if metadata.len() == 0 {
        return Err(Refusal::Unsupported);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    (&mut file)
        .take(MAX_REPLY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Refusal::Unreadable)?;
    if bytes.len() as u64 != metadata.len() {
        return Err(Refusal::Unreadable);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let mime = match ext.as_deref() {
        Some("mov") => "video/quicktime",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg" | "opus") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("aac") => "audio/aac",
        Some("srt" | "vtt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    Ok((bytes, mime))
}

#[cfg(test)]
pub(super) fn drain_outbound_queue(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
) {
    drain_outbound_queue_at(bot, tracker, queue, heartbeat, Instant::now());
}

/// Sends what is due. The chats a message to which was given up on, as sending it again could
/// post it twice.
pub(super) fn drain_outbound_queue_with_retry_bounds(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
    retry_min: Duration,
    retry_max: Duration,
) -> BTreeSet<i64> {
    drain_outbound_queue_with_retry_bounds_at(
        bot,
        tracker,
        queue,
        heartbeat,
        retry_min,
        retry_max,
        Instant::now(),
    )
}

pub(super) fn send_outbound_payload(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    payload: &OutboundPayload,
) -> Result<()> {
    match payload {
        OutboundPayload::Chunk(chunk) => {
            send_chunk(bot, tracker, chat_id, thread_id, reply_to_message_id, chunk).map(|_| ())
        }
        OutboundPayload::Photo(image) => {
            send_photo(bot, tracker, chat_id, thread_id, reply_to_message_id, image).map(|_| ())
        }
        OutboundPayload::MediaGroup(images) => send_media_group(
            bot,
            tracker,
            chat_id,
            thread_id,
            reply_to_message_id,
            images,
        )
        .map(|_| ()),
        OutboundPayload::Video {
            bytes,
            name,
            mime,
            caption,
        } => send_video(
            bot,
            tracker,
            ReplyTarget {
                chat_id,
                thread_id,
                reply_to_message_id,
            },
            OutboundFile {
                caption: caption.as_deref(),
                filename: name,
                mime,
                bytes,
            },
        )
        .map(|_| ()),
        OutboundPayload::Audio {
            bytes,
            name,
            mime,
            caption,
        } => send_audio(
            bot,
            tracker,
            ReplyTarget {
                chat_id,
                thread_id,
                reply_to_message_id,
            },
            OutboundFile {
                caption: caption.as_deref(),
                filename: name,
                mime,
                bytes,
            },
        )
        .map(|_| ()),
        OutboundPayload::Document {
            bytes,
            name,
            mime,
            caption,
            disable_content_type_detection,
        } => send_document(
            bot,
            tracker,
            ReplyTarget {
                chat_id,
                thread_id,
                reply_to_message_id,
            },
            *disable_content_type_detection,
            OutboundFile {
                caption: caption.as_deref(),
                filename: name,
                mime,
                bytes,
            },
        )
        .map(|_| ()),
    }
}

#[cfg(test)]
pub(super) fn drain_outbound_queue_at(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
    now: Instant,
) {
    drain_outbound_queue_with_retry_bounds_at(
        bot,
        tracker,
        queue,
        heartbeat,
        Duration::from_secs(1),
        Duration::from_secs(60),
        now,
    );
}

fn drain_outbound_queue_with_retry_bounds_at(
    bot: &BotClient,
    tracker: &mut RecentMessages,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
    retry_min: Duration,
    retry_max: Duration,
    now: Instant,
) -> BTreeSet<i64> {
    let mut dropped = BTreeSet::new();
    while let Some(front) = queue.front_mut() {
        heartbeat.beat();
        if front.next_attempt_at > now {
            break;
        }
        let send_result = send_outbound_payload(
            bot,
            tracker,
            front.chat_id,
            front.thread_id,
            front.reply_to_message_id,
            &front.payload,
        );
        match send_result {
            Ok(()) => {
                queue.pop_front();
            }
            Err(err) => {
                if let Some(refused) = err.downcast_ref::<api::Refused>()
                    && let Some(delay) = refused.retry_after
                {
                    let min = retry_min.min(retry_max);
                    let clamped = delay.clamp(min, retry_max);
                    front.next_attempt_at = now + clamped;
                    eprintln!(
                        "vendetta-telegram-group: Telegram rate limited chat {}; retrying chunk in {}s",
                        front.chat_id,
                        clamped.as_secs()
                    );
                    break;
                }
                eprintln!(
                    "vendetta-telegram-group: dropping outbound chunk for chat {}: {err:#}",
                    front.chat_id
                );
                dropped.insert(front.chat_id);
                queue.pop_front();
            }
        }
    }
    dropped
}
