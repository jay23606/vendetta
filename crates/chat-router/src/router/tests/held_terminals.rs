//! What waits on a terminal that no card can show for, and cards whose
//! terminal moves on with nothing said of it.

use super::question_menus::{cards, screen_dialog, sent_prompts};
use super::*;
use std::time::Duration;

type Chat = (TempDir, Arc<Mutex<Harness>>, Router, Destination);

/// An idle Codex's chat, read only on events; `marks` as the app has it.
fn chat(marks: bool) -> (Chat, Arc<crate::inbox::Inbox>) {
    let (directory, harness, mut router) = platform_fixture("idle", !marks);
    {
        let mut h = harness.lock();
        h.question_cards = marks;
        h.holds_behind_questions = marks;
        h.agents[0]["provider"] = json!("codex");
    }
    let inbox = Arc::new(crate::inbox::Inbox::default());
    router.set_inbox(inbox.clone());
    ticks(&mut router, 3);
    let destination = router.state.topics[0].destination.clone().unwrap();
    ((directory, harness, router, destination), inbox)
}

fn ticks(router: &mut Router, count: usize) {
    for _ in 0..count {
        router.tick().unwrap();
    }
}

fn say(harness: &Arc<Mutex<Harness>>, sequence: i64, destination: &Destination, text: &str) {
    let mut message = rich_update(sequence, destination.clone());
    message.text = Some(text.into());
    harness.lock().rich_updates.push(message);
}

fn texts(harness: &Arc<Mutex<Harness>>) -> Vec<String> {
    let sent = sent_prompts(harness);
    let last = |sent: &String| sent.lines().last().unwrap_or_default().to_owned();
    sent.iter().map(last).collect()
}

fn told(harness: &Arc<Mutex<Harness>>, text: &str) -> usize {
    let said = sent_texts(harness);
    said.iter().filter(|said| said.contains(text)).count()
}

fn reads(harness: &Arc<Mutex<Harness>>) -> usize {
    let calls = &harness.lock().calls;
    let read = calls.iter().filter(|(name, _)| name == "read_agent_dialog");
    read.count()
}

#[test]
fn messages_wait_in_order_while_a_draft_or_an_unknown_screen_has_the_terminal() {
    for (held, why) in [
        ("terminal_draft", "Something half written"),
        ("terminal_unknown", "something Vendetta does not recognise"),
    ] {
        for marks in [true, false] {
            let ((_directory, harness, mut router, destination), _inbox) = chat(marks);
            harness.lock().terminal_held = Some(held.into());
            say(&harness, 1, &destination, "first");
            ticks(&mut router, 2);
            say(&harness, 2, &destination, "second");
            ticks(&mut router, 3);
            assert_eq!(texts(&harness), ["first"], "{held}: refused once");
            assert_eq!(told(&harness, why), 1, "{held}");
            assert_eq!(told(&harness, "Nothing was submitted"), 0, "{held}");
            assert!(cards(&harness).is_empty());
            harness.lock().terminal_held = None;
            ticks(&mut router, 5);
            assert_eq!(texts(&harness), ["first", "first", "second"], "{held}");
            assert!(router.held_prompts.is_empty() && router.state.held_inputs.is_empty());
            // Free again, it is not looked at any more.
            let before = reads(&harness);
            ticks(&mut router, 3);
            assert_eq!(reads(&harness), before, "{held}");
        }
    }
}

#[test]
fn a_terminal_that_no_card_shows_for_is_read_at_a_pace_while_a_message_waits() {
    let ((_directory, harness, mut router, destination), _inbox) = chat(true);
    router.uncarded_every = Duration::from_secs(3600);
    harness.lock().terminal_held = Some("terminal_draft".into());
    say(&harness, 1, &destination, "first");
    ticks(&mut router, 2);
    let before = reads(&harness);
    ticks(&mut router, 5);
    assert_eq!(reads(&harness), before);
    router.uncarded_every = Duration::ZERO;
    ticks(&mut router, 1);
    assert_eq!(reads(&harness), before + 1);
}

/// Dropped by `/stop`, nothing waits, and nothing is read for it.
#[test]
fn stop_drops_what_waits_on_a_draft() {
    let ((_directory, harness, mut router, destination), _inbox) = chat(false);
    harness.lock().terminal_held = Some("terminal_draft".into());
    say(&harness, 1, &destination, "first");
    ticks(&mut router, 2);
    say(&harness, 2, &destination, "/stop");
    ticks(&mut router, 2);
    assert_eq!(told(&harness, "that waited for the agent was dropped"), 1);
    let before = reads(&harness);
    harness.lock().terminal_held = None;
    ticks(&mut router, 3);
    assert_eq!(texts(&harness), ["first"]);
    assert_eq!(reads(&harness), before);
}

/// The draft becomes a menu: its card shows, and the message waits behind it.
#[test]
fn a_menu_opened_where_a_draft_was_has_its_card() {
    let ((_directory, harness, mut router, destination), _inbox) = chat(true);
    harness.lock().terminal_held = Some("terminal_draft".into());
    say(&harness, 1, &destination, "first");
    ticks(&mut router, 2);
    {
        let mut h = harness.lock();
        h.terminal_held = None;
        h.dialog = Some(screen_dialog(&"e".repeat(32)));
    }
    ticks(&mut router, 3);
    assert_eq!(cards(&harness).len(), 1);
    assert_eq!(texts(&harness), ["first"]);
    harness.lock().dialog = None;
    ticks(&mut router, 3);
    assert_eq!(texts(&harness), ["first", "first"]);
}

/// Its answer opens another question, which no event tells: that one's card
/// shows as well.
#[test]
fn the_next_question_of_a_terminal_has_its_card_with_no_event() {
    let ((_directory, harness, mut router, destination), _inbox) = chat(true);
    harness.lock().dialog_on_input = Some(screen_dialog(&"e".repeat(32)));
    say(&harness, 1, &destination, "/model");
    ticks(&mut router, 2);
    assert_eq!(cards(&harness).len(), 1);
    harness.lock().next_dialog = Some(screen_dialog(&"f".repeat(32)));
    click(&harness, 2, destination, &button(&harness, "2"));
    ticks(&mut router, 3);
    assert_eq!(cards(&harness).len(), 2);
}

/// A card nothing waits behind, answered in the terminal: read now and then,
/// it goes.
#[test]
fn a_card_goes_once_its_terminal_is_answered_there_with_no_event() {
    let ((_directory, harness, mut router, _), inbox) = chat(true);
    router.card_every = Duration::from_secs(3600);
    {
        let mut h = harness.lock();
        h.agents[0]["state"] = json!("input");
        h.agents[0]["question_pending"] = json!(true);
        h.agents[0]["updated_ms"] = json!(5);
        h.dialog = Some(screen_dialog(&"e".repeat(32)));
    }
    inbox.push(vendetta_protocol::Event::Agents);
    ticks(&mut router, 3);
    assert_eq!(cards(&harness).len(), 1);
    let before = reads(&harness);
    ticks(&mut router, 5);
    assert_eq!(reads(&harness), before, "no event, no reading");
    harness.lock().dialog = Some(screen_dialog(&"f".repeat(32)));
    ticks(&mut router, 1);
    assert_eq!(cards(&harness).len(), 1);
    router.card_every = Duration::ZERO;
    ticks(&mut router, 1);
    assert_eq!(cards(&harness).len(), 2, "the question there now");
    harness.lock().dialog = None;
    ticks(&mut router, 1);
    assert!(router.dialogs.is_empty() && router.questions.is_empty());
}

/// An answer its terminal did not take leaves the card for another.
#[test]
fn an_answer_the_terminal_did_not_take_is_said_and_can_be_given_again() {
    let ((_directory, harness, mut router, destination), _inbox) = chat(true);
    harness.lock().dialog_on_input = Some(screen_dialog(&"e".repeat(32)));
    say(&harness, 1, &destination, "/model");
    ticks(&mut router, 2);
    harness.lock().dialog_receipt = Some(json!({"id": "live-a", "answered": false,
        "rejected": true, "reason": "not_taken"}));
    click(&harness, 2, destination.clone(), &button(&harness, "2"));
    ticks(&mut router, 1);
    let said = harness.lock().callbacks.clone();
    assert!(
        said.iter()
            .any(|(_, text)| text.contains("did not take that answer")),
        "{said:?}"
    );
    harness.lock().dialog_receipt = None;
    click(&harness, 3, destination, &button(&harness, "2"));
    ticks(&mut router, 3);
    assert!(harness.lock().dialog.is_none());
    assert_eq!(texts(&harness), ["/model", "/model"]);
}

/// An approval its state does not tell of is on its screen alone: messages
/// wait for it, and the chat is told once.
#[test]
fn a_message_waits_for_an_approval_only_the_screen_shows() {
    let ((_directory, harness, mut router, destination), _inbox) = chat(false);
    harness.lock().terminal_held = Some("approval".into());
    say(&harness, 1, &destination, "first");
    ticks(&mut router, 6);
    assert_eq!(texts(&harness), ["first"]);
    assert_eq!(told(&harness, "Held: it goes once"), 1);
    harness.lock().terminal_held = None;
    ticks(&mut router, 3);
    assert_eq!(texts(&harness), ["first", "first"]);
}

/// A photo and a voice note wait as a text does, and go once.
#[test]
fn a_photo_and_a_voice_note_wait_for_the_terminal() {
    for (held, card, photo) in [
        (Some("terminal_draft"), 0, false),
        (None, 1, false),
        (Some("terminal_draft"), 0, true),
        (None, 1, true),
    ] {
        let (_directory, harness, mut router) = voice_fixture("idle", "spoken sentinel");
        {
            let mut h = harness.lock();
            h.question_cards = true;
            h.holds_behind_questions = true;
            h.terminal_held = held.map(Into::into);
            h.dialog_on_input = (card > 0).then(|| screen_dialog(&"e".repeat(32)));
            h.native_images.insert("live-a".into());
            h.photos.insert("photo".into(), image_bytes());
        }
        if photo {
            let destination = router.state.topics[0].destination.clone().unwrap();
            let mut message = rich_update(1, destination);
            message.text = Some("look".into());
            message.photo = Some(vendetta_media::RemotePhoto {
                id: "photo".into(),
                unique_id: "private-photo".into(),
                size: None,
            });
            harness.lock().rich_updates.push(message);
        } else {
            queue_voice(&router, &harness, 1);
        }
        ticks(&mut router, 1);
        settle_voice(&mut router).unwrap();
        ticks(&mut router, 1);
        let sent = || {
            let calls = mutations(&harness);
            let tried =
                |(name, _): &&(String, Value)| name == "send_message" || name == "send_image";
            calls.iter().filter(tried).count()
        };
        assert_eq!(sent(), 1, "{held:?}: refused");
        assert_eq!(router.held_prompts.len(), 1, "{held:?}");
        assert_eq!(cards(&harness).len(), card);
        {
            let mut h = harness.lock();
            h.terminal_held = None;
            h.dialog = None;
        }
        ticks(&mut router, 3);
        settle_voice(&mut router).unwrap();
        ticks(&mut router, 2);
        assert_eq!(sent(), 2, "{held:?} {photo}: goes once");
        assert!(router.held_prompts.is_empty());
    }
}
