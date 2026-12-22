//! An agent that takes its time to exit after /stop or /delete: what waits, and how it ends.

use super::expiry::backdate_fences;
use super::question_menus::sent_prompts;
use super::*;

/// A chat whose agent was told to exit by `command` and still runs.
fn stopping(command: &str) -> (TempDir, Arc<Mutex<Harness>>, Router) {
    stopping_on(true, command)
}

fn stopping_on(telegram: bool, command: &str) -> (TempDir, Arc<Mutex<Harness>>, Router) {
    let (directory, harness, mut router) = platform_fixture("running", telegram);
    router.tick().unwrap();
    harness.lock().close_stopping = true;
    say(&mut router, &harness, 10, command);
    if command == "/delete" && !router.delete_confirmations.is_empty() {
        router.handle(&delete_click(&router, true)).unwrap();
    }
    assert!(matches!(
        router.state.topics[0].pending,
        Some(Pending::Terminate { .. })
    ));
    (directory, harness, router)
}

fn say(router: &mut Router, harness: &Arc<Mutex<Harness>>, sequence: i64, text: &str) {
    update(router, harness, sequence, text, false);
    router.tick().unwrap();
}

/// The exact process exits: its history entry says so, and a resume starts
/// the conversation's next one.
fn exit(harness: &Arc<Mutex<Harness>>) {
    prepare_dead_resume(harness);
    harness.lock().resumed_agents.as_mut().unwrap()[0]["state"] = json!("idle");
}

fn said(harness: &Arc<Mutex<Harness>>, words: &str) -> usize {
    let sent = sent_text(harness);
    sent.iter().filter(|text| text.contains(words)).count()
}

fn closes(harness: &Arc<Mutex<Harness>>) -> usize {
    let mutations = mutations(harness);
    mutations
        .iter()
        .filter(|(name, _)| name == "close_agent")
        .count()
}

#[test]
fn a_stop_ends_the_pause_at_the_exit() {
    let (_directory, harness, mut router) = stopping("/stop");
    router.tick().unwrap();
    assert!(router.state.topics[0].pending.is_some(), "it still runs");
    exit(&harness);
    router.tick().unwrap();
    assert!(router.state.topics[0].pending.is_none());
    assert!(router.state.topics[0].closed);
    assert_eq!(said(&harness, "send a new prompt here to restore it."), 1);
    assert!(resume_calls(&harness).is_empty());
    router.tick().unwrap();
    assert_eq!(said(&harness, "Agent exit confirmed."), 1);
    assert_eq!(closes(&harness), 1);
}

#[test]
fn messages_sent_while_it_stops_restore_the_conversation_in_order() {
    let (directory, harness, mut router) = stopping("/stop");
    say(&mut router, &harness, 11, "first waiting");
    say(&mut router, &harness, 12, "second waiting");
    assert!(sent_prompts(&harness).is_empty());
    assert_eq!(said(&harness, "Held: it goes to the agent once"), 2);
    let stored = fs::read_to_string(directory.path().join("state.json")).unwrap();
    assert!(!stored.contains("waiting\""), "{stored}");
    // Anything but a message is refused, and signals nothing.
    say(&mut router, &harness, 13, "/stop");
    say(&mut router, &harness, 14, "/delete");
    say(&mut router, &harness, 15, "/new");
    assert_eq!(said(&harness, "The agent is still stopping. Nothing"), 3);
    assert_eq!(closes(&harness), 1);
    exit(&harness);
    router.tick().unwrap();
    assert_eq!(said(&harness, "The 2 messages you sent meanwhile go"), 1);
    assert_eq!(resume_calls(&harness).len(), 1);
    let sends: Vec<_> = mutations(&harness)
        .into_iter()
        .filter(|(name, _)| name == "send_message")
        .map(|(_, args)| args)
        .collect();
    assert_eq!(
        sends,
        [
            json!({"id":"resumed","text":"first waiting"}),
            json!({"id":"resumed","text":"second waiting"}),
        ]
    );
    assert!(router.state.held_inputs.is_empty());
    assert!(router.held_prompts.is_empty());
}

#[test]
fn a_restored_terminal_not_ready_keeps_the_rest_waiting_in_order() {
    let (_directory, harness, mut router) = stopping("/stop");
    for (sequence, text) in [(11, "one"), (12, "two"), (13, "three")] {
        say(&mut router, &harness, sequence, text);
    }
    exit(&harness);
    harness.lock().resumed_agents.as_mut().unwrap()[0]["state"] = json!("approval");
    let _ = router.tick();
    assert!(sent_prompts(&harness).is_empty());
    assert_eq!(router.held_prompts["conversation-a"].len(), 3);
    harness.lock().agents[0]["state"] = json!("idle");
    for _ in 0..4 {
        let _ = router.tick();
    }
    assert_eq!(sent_prompts(&harness), ["one", "two", "three"]);
    assert_eq!(resume_calls(&harness).len(), 1);
    assert!(router.state.held_inputs.is_empty());
}

#[test]
fn an_agent_gone_from_the_listing_keeps_the_pause_until_its_exit_is_proven() {
    let (_directory, harness, mut router) = stopping("/stop");
    harness.lock().agents.clear();
    harness.lock().history.clear();
    say(&mut router, &harness, 11, "waiting");
    assert!(router.state.topics[0].pending.is_some());
    assert_eq!(router.held_prompts["conversation-a"].len(), 1);
    assert_eq!(said(&harness, "changed before readiness"), 0);
    harness.lock().gone.0 = true;
    let _ = router.tick();
    assert!(router.state.topics[0].pending.is_none());
    assert_eq!(said(&harness, "Agent exit confirmed."), 1);
}

#[test]
fn a_conversation_resumed_elsewhere_gets_what_waited_and_is_not_deleted() {
    for command in ["/stop", "/delete"] {
        let (_directory, harness, mut router) = stopping(command);
        if command == "/stop" {
            say(&mut router, &harness, 11, "waiting");
        }
        exit(&harness);
        {
            let mut h = harness.lock();
            h.agents = h.resumed_agents.take().unwrap();
        }
        for _ in 0..3 {
            router.tick().unwrap();
        }
        assert!(router.state.topics[0].pending.is_none(), "{command}");
        assert!(resume_calls(&harness).is_empty());
        assert_eq!(closes(&harness), 1);
        assert!(harness.lock().lifecycle.is_empty());
        assert!(harness.lock().deleted_topics.is_empty());
        if command == "/stop" {
            assert_eq!(sent_prompts(&harness), ["waiting"]);
        } else {
            assert_eq!(said(&harness, "so nothing was deleted"), 1);
        }
    }
}

#[test]
fn a_deletion_finishes_once_its_agent_has_exited() {
    for (telegram, restarted) in [(true, false), (true, true), (false, false)] {
        let (directory, harness, mut router) = stopping_on(telegram, "/delete");
        assert_eq!(said(&harness, "are deleted once it has exited."), 1);
        say(&mut router, &harness, 11, "too late");
        assert_eq!(said(&harness, "Nothing was sent."), 1);
        assert!(harness.lock().lifecycle.is_empty());
        assert!(harness.lock().deleted_topics.is_empty());
        if restarted {
            drop(router);
            router = reopen(&directory, &harness);
        }
        exit(&harness);
        router.tick().unwrap();
        assert_eq!(harness.lock().lifecycle, ["conversation deleted"]);
        assert!(router.state.topics[0].pending.is_none());
        assert!(resume_calls(&harness).is_empty());
        assert!(sent_prompts(&harness).is_empty());
        assert_eq!(closes(&harness), 1);
    }
}

#[test]
fn what_waits_through_a_restart_is_said_to_be_unsent_and_the_pause_still_ends() {
    let (directory, harness, mut router) = stopping("/stop");
    say(&mut router, &harness, 11, "waiting");
    drop(router);
    let mut router = reopen(&directory, &harness);
    router.tick().unwrap();
    assert_eq!(said(&harness, "1 unsent prompt(s)"), 1);
    exit(&harness);
    router.tick().unwrap();
    assert!(router.state.topics[0].pending.is_none());
    assert!(sent_prompts(&harness).is_empty());
}

#[test]
fn what_waits_for_an_agent_that_never_exits_goes_to_it_after_the_timeout() {
    let (_directory, harness, mut router) = stopping("/stop");
    say(&mut router, &harness, 11, "waiting");
    router.tick().unwrap();
    backdate_fences(&mut router);
    harness.lock().agents[0]["state"] = json!("idle");
    router.tick().unwrap();
    assert_eq!(said(&harness, "An earlier stop here"), 1);
    assert_eq!(
        mutations(&harness).last().unwrap(),
        &(
            "send_message".into(),
            json!({"id":"live-a","text":"waiting"})
        )
    );
}

#[test]
fn a_stop_whose_answer_was_lost_drops_what_came_before_it_at_the_exit() {
    let (_directory, harness, mut router) = platform_fixture("running", true);
    router.tick().unwrap();
    harness.lock().fail_close = true;
    let destination = router.state.topics[0].destination.clone().unwrap();
    let mut earlier = rich_update(5, destination);
    earlier.text = Some("earlier".into());
    assert!(
        router
            .hold_input(&earlier, "conversation-a", "process-a", "")
            .unwrap()
    );
    update(&mut router, &harness, 10, "/stop", false);
    let _ = router.tick();
    assert!(router.state.topics[0].pending.is_some());
    let _ = router.tick();
    say(&mut router, &harness, 11, "later");
    exit(&harness);
    router.tick().unwrap();
    assert_eq!(
        said(
            &harness,
            "The message that waited for the agent was dropped."
        ),
        1
    );
    assert_eq!(sent_prompts(&harness), ["later"]);
}

/// What refuses a stop or a deletion before the agent is signaled says why:
/// nothing was attempted, so nothing is called uncertain, and the chat goes on.
#[test]
fn a_stop_or_deletion_refused_before_the_signal_says_why() {
    for command in ["/stop", "/delete"] {
        for (case, why) in [
            ("approval", "The agent waits on an approval, so"),
            ("question", "The agent waits on a question, so"),
            ("unknown", "What the agent does now is unknown, so"),
            ("discovery", "The agent could not be checked, so"),
            ("replaced", "Another agent runs this chat's conversation"),
            ("unlisted", "nothing confirms that it exited"),
        ] {
            let case_name = format!("{command} {case}");
            let (_directory, harness, mut router) = platform_fixture("running", true);
            router.tick().unwrap();
            if command == "/delete" {
                say(&mut router, &harness, 10, command);
            }
            {
                let mut h = harness.lock();
                match case {
                    "approval" | "unknown" => h.agents[0]["state"] = json!(case),
                    "question" => h.agents[0]["question_pending"] = json!(true),
                    "discovery" => h.fail_discovery = true,
                    "replaced" => h.agents[0]["process_key"] = json!("process-other"),
                    _ => h.agents.clear(),
                }
            }
            let asked = if command == "/delete" {
                delete_click(&router, true)
            } else {
                let mut typed =
                    rich_update(10, router.state.topics[0].destination.clone().unwrap());
                typed.text = Some(command.into());
                typed
            };
            router.handle(&asked).unwrap();
            assert_eq!(said(&harness, why), 1, "{case_name}");
            assert_eq!(said(&harness, "uncertain"), 0, "{case_name}");
            assert!(router.state.topics[0].pending.is_none(), "{case_name}");
            assert_eq!(closes(&harness), 0, "{case_name}");
        }
    }
}
