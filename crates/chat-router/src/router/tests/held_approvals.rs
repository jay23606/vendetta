//! Messages sent while the agent waits on a permission dialog: held, then sent once it closes.

use super::question_menus::sent_prompts;
use super::*;

fn set_state(harness: &Arc<Mutex<Harness>>, state: &str) {
    harness.lock().agents[0]["state"] = json!(state);
}

fn ticks(router: &mut Router, count: usize) {
    for _ in 0..count {
        router.tick().unwrap();
    }
}

#[test]
fn messages_wait_for_an_approval_and_go_once_in_order() {
    for telegram in [true, false] {
        let (directory, harness, mut router) = platform_fixture("approval", telegram);
        router.tick().unwrap();
        update(&mut router, &harness, 1, "first held sentinel", false);
        router.tick().unwrap();
        update(&mut router, &harness, 2, "/compact", false);
        router.tick().unwrap();
        // A reply is no answer to the dialog: it waits as any message does.
        let mut reply = rich_update(3, router.state.topics[0].destination.clone().unwrap());
        reply.text = Some("third held sentinel".into());
        reply.reply_to = Some("an-earlier-message".into());
        harness.lock().rich_updates.push(reply);
        ticks(&mut router, 3);
        assert!(mutations(&harness).is_empty(), "nothing goes meanwhile");
        let raw = fs::read_to_string(directory.path().join("state.json")).unwrap();
        assert!(!raw.contains("held sentinel"), "kept in memory only");
        // The dialog's end may read unknown first.
        set_state(&harness, "unknown");
        router.tick().unwrap();
        assert!(mutations(&harness).is_empty());
        set_state(&harness, "running");
        ticks(&mut router, 6);
        let sent = sent_prompts(&harness);
        assert_eq!(sent.len(), 3, "{sent:?}");
        assert!(sent[0].contains("first held sentinel"), "{sent:?}");
        assert!(sent[1].contains("/compact"), "{sent:?}");
        assert!(sent[2].contains("third held sentinel"), "{sent:?}");
    }
}

#[test]
fn a_chat_that_marks_no_message_says_it_is_held() {
    let (_directory, harness, mut router) = fixture("approval");
    router.tick().unwrap();
    update(&mut router, &harness, 1, "hello", false);
    router.tick().unwrap();
    let sent = sent_texts(&harness);
    assert!(
        sent.iter()
            .any(|text| text.contains("once its permission dialog is answered")),
        "{sent:?}"
    );
}

#[test]
fn stop_drops_what_waits_for_an_approval() {
    let (_directory, harness, mut router) = fixture("approval");
    router.tick().unwrap();
    update(&mut router, &harness, 1, "dropped sentinel", false);
    router.tick().unwrap();
    update(&mut router, &harness, 2, "/stop", false);
    router.tick().unwrap();
    let said = sent_texts(&harness).pop().unwrap();
    assert!(said.contains("was dropped"), "{said}");
    set_state(&harness, "idle");
    ticks(&mut router, 3);
    assert!(mutations(&harness).is_empty());
}

#[test]
fn a_message_an_approval_overtakes_waits_behind_it() {
    let (_directory, harness, mut router) = fixture("running");
    router.tick().unwrap();
    {
        let mut harness = harness.lock();
        harness.input_receipt = Some(
            json!({"id": "live-a", "submitted": false, "rejected": true, "reason": "approval"}),
        );
        harness.readiness_block = Some("approval".into());
    }
    update(&mut router, &harness, 1, "overtaken sentinel", false);
    router.tick().unwrap();
    // Refused by the worker, so it reached no agent.
    assert_eq!(sent_prompts(&harness).len(), 1);
    set_state(&harness, "approval");
    {
        let mut harness = harness.lock();
        harness.input_receipt = None;
        harness.readiness_block = None;
    }
    ticks(&mut router, 2);
    assert_eq!(sent_prompts(&harness).len(), 1);
    set_state(&harness, "running");
    ticks(&mut router, 3);
    let sent = sent_prompts(&harness);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[1].contains("overtaken sentinel"));
}
