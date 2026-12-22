//! Unit tests for `telegram-group` inbound update decoding and outbound Bot API sends.

use super::*;
use crate::config::GroupBinding;
use serde_json::json;
use std::{
    io::{Read as _, Write as _},
    net::TcpListener,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};
use vendetta_telegram_bot::api::BotIdentity;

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

static NONE: RecentMessages = RecentMessages {
    per_chat: BTreeMap::new(),
};

fn known(bot: &RecentMessages) -> KnownMessages<'_> {
    KnownMessages {
        bot,
        addressed: &NONE,
    }
}

#[test]
fn gating_rejects_unbound_chat_bots_unauthorized_and_unaddressed_messages() {
    let bot = bot_identity();
    let b = binding(-1001, vec![42]);
    let tracker = RecentMessages::default();
    let find = |cid| (cid == b.chat_id).then_some(&b);

    // Wrong chat_id
    let u = group_msg(
        -1002,
        42,
        "@my_group_bot hi",
        json!([{"type": "mention", "offset": 0, "length": 13}]),
    );
    assert!(
        decode_update(&u, &bot, find, &[], known(&tracker))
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
        decode_update(&u, &bot, find, &[], known(&tracker))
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
        decode_update(&u, &bot, find, &[42], known(&tracker))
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
        decode_update(&u, &bot, |_| Some(&b_empty), &[], known(&tracker))
            .unwrap()
            .inbound
            .is_none()
    );

    // Unmentioned non-reply message
    let u = group_msg(-1001, 42, "just chatting", json!([]));
    assert!(
        decode_update(&u, &bot, find, &[], known(&tracker))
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
        decode_update(&u, &bot, find, &[], known(&tracker))
            .unwrap()
            .inbound
            .is_none()
    );
}

#[test]
fn forum_supergroup_topics_preserve_thread_id_for_mentions_and_bot_replies() {
    let bot = bot_identity();
    let b = binding(-1001, vec![888]);
    let mut tracker = RecentMessages::default();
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
    let inbound = decode_update(&mention_in_topic, &bot, find, &[], known(&tracker))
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
        decode_update(&plain_in_topic, &bot, find, &[], known(&tracker))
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
    let inbound = decode_update(&reply_in_topic, &bot, find, &[], known(&tracker))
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
    let tracker = RecentMessages::default();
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
    let decoded = decode_update(&u, &bot, find, &[42], known(&tracker)).unwrap();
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
    let inbound = decode_update(&u, &bot, find, &[42], known(&tracker))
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
        decode_update(&u, &bot, find, &[42], known(&tracker))
            .unwrap()
            .inbound
            .is_none()
    );
}

#[test]
fn reply_to_bot_or_tracked_message_includes_bounded_quote_and_sender_fallback() {
    let bot = bot_identity();
    let b = binding(-1001, vec![99]);
    let mut tracker = RecentMessages::default();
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
    let inbound = decode_update(&u, &bot, find, &[], known(&tracker))
        .unwrap()
        .inbound
        .unwrap();
    match inbound.action {
        InboundAction::Prompt { text, .. } => {
            assert!(text.starts_with("[Telegram user 99]: why did it fail?\n\n[Replying to]: "));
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
    let mut tracker = RecentMessages::default();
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
    let mut tracker = RecentMessages::default();
    let chunks = render_markdown_default("**bold**");
    let err = send_chunk(&bot, &mut tracker, -1001, Some(12), Some(55), &chunks[0]).unwrap_err();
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
    let tracker = RecentMessages::default();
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
    let inbound = decode_update(&photo_caption, &bot, find, &[], known(&tracker))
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
    let inbound = decode_update(&img_doc, &bot, find, &[], known(&tracker))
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
    let inbound = decode_update(&pdf_doc, &bot, find, &[], known(&tracker))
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
    let inbound = decode_update(&voice_reply, &bot, find, &[], known(&tracker))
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
    let inbound = decode_update(&reply_to_photo, &bot, find, &[], known(&tracker))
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
    match decode_update(&album_1, &bot, find, &[], known(&tracker))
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
    match decode_update(&album_2, &bot, find, &[], known(&tracker))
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
    match decode_update(&video_msg, &bot, find, &[], known(&tracker))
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
    match decode_update(&audio_msg, &bot, find, &[], known(&tracker))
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
    match decode_update(&reply_to_video_and_anim, &bot, find, &[], known(&tracker))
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
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc,
        0xff, 0x1f, 0x00, 0x03, 0x03, 0x02, 0x00, 0xee, 0xa3, 0x45, 0x99, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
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
    let mut tracker = RecentMessages::default();
    let img = Image::from_bytes(TEST_PNG.to_vec()).unwrap();
    let img2 = Image::from_bytes(TEST_PNG.to_vec()).unwrap();

    let id1 = send_photo(&bot, &mut tracker, -1001, Some(77), Some(55), &img).unwrap();
    assert_eq!(id1, Some(801));
    let ids =
        send_media_group(&bot, &mut tracker, -1001, Some(77), Some(55), &[img, img2]).unwrap();
    assert_eq!(ids, vec![802, 803]);
    let target = ReplyTarget {
        chat_id: -1001,
        thread_id: Some(77),
        reply_to_message_id: Some(55),
    };
    let id4 = send_document(
        &bot,
        &mut tracker,
        target,
        false,
        OutboundFile {
            caption: Some("report"),
            filename: "report.pdf",
            mime: "application/pdf",
            bytes: b"%PDF-1.4\n",
        },
    )
    .unwrap();
    assert_eq!(id4, Some(804));
    let id5 = send_video(
        &bot,
        &mut tracker,
        target,
        OutboundFile {
            caption: Some("clip"),
            filename: "clip.mp4",
            mime: "video/mp4",
            bytes: b"\x00\x00\x00\x18ftypmp42",
        },
    )
    .unwrap();
    assert_eq!(id5, Some(805));
    let id6 = send_audio(
        &bot,
        &mut tracker,
        target,
        OutboundFile {
            caption: Some("track"),
            filename: "track.mp3",
            mime: "audio/mpeg",
            bytes: b"ID3",
        },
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

#[test]
fn a_follow_up_to_ones_own_request_works_in_a_topic_with_a_caption_a_voice_note_or_an_album() {
    let bot = bot_identity();
    let b = binding(-1001, vec![42]);
    let find = |id: i64| (id == -1001).then_some(&b);
    let bot_ids = RecentMessages::default();
    let request = json!({
        "message_id": 200,
        "from": {"id": 42, "is_bot": false, "username": "alice"},
        "chat": {"id": -1001, "type": "supergroup"},
        "message_thread_id": 77,
        "photo": [{"file_id": "p0", "file_unique_id": "up0", "width": 10, "height": 10}],
        "caption": "@my_group_bot look",
        "caption_entities": [{"type": "mention", "offset": 0, "length": 13}]
    });
    let decode = |extra: Value| {
        let mut message = json!({
            "message_id": 201,
            "from": {"id": 42, "is_bot": false, "username": "alice"},
            "chat": {"id": -1001, "type": "supergroup"},
            "message_thread_id": 77,
            "is_topic_message": true,
            "date": 1700000005,
            "reply_to_message": request
        });
        for (key, value) in extra.as_object().unwrap() {
            message[key] = value.clone();
        }
        let update = json!({"update_id": 1, "message": message});
        decode_update(&update, &bot, find, &[], known(&bot_ids))
            .unwrap()
            .inbound
    };
    let prompt = |extra: Value| {
        let inbound = decode(extra).unwrap();
        assert_eq!(inbound.thread_id, Some(77));
        match inbound.action {
            InboundAction::Prompt { text, media } => (text, media),
            other => panic!("expected Prompt, got {other:?}"),
        }
    };
    let photo = json!([{"file_id": "p1", "file_unique_id": "up1", "width": 10, "height": 10}]);

    let (text, media) = prompt(json!({"photo": photo, "caption": "and this"}));
    assert_eq!(
        text,
        "[Telegram @alice]: and this\n\n[Replying to]: @my_group_bot look"
    );
    let ids: Vec<_> = media.photos.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["p0", "p1"], "the quoted photo, then its own");

    let (_, media) = prompt(json!({
        "voice": {"file_id": "v1", "file_unique_id": "uv1", "duration": 3}
    }));
    assert_eq!(media.voices.len(), 1);

    match decode(json!({"photo": photo, "media_group_id": "grp-1"}))
        .unwrap()
        .action
    {
        InboundAction::AlbumMember(member) => assert!(member.addressed),
        other => panic!("expected AlbumMember, got {other:?}"),
    }
    assert_eq!(
        decode(json!({"text": "/status"})).unwrap().action,
        InboundAction::Status
    );

    // A topic's first message is what every message in it replies to: no follow-up.
    let opener = json!({
        "message_id": 77,
        "from": {"id": 42, "is_bot": false},
        "chat": {"id": -1001, "type": "supergroup"},
        "forum_topic_created": {"name": "ops", "icon_color": 1}
    });
    assert!(decode(json!({"text": "chatting", "reply_to_message": opener})).is_none());
}
