//! One topic per conversation across the fleet: the coordinator's app sees
//! the worker it is relayed through unwrapped and every other wrapped, so as
//! the relay moves a conversation comes under the other form of its key.
use super::*;

const A: &str = "00112233aabbccdd";
const B: &str = "ffeeddccbbaa9988";

fn inner() -> String {
    vendetta_protocol::serialized_key("conversation", &["omp", "session-a"])
}

fn on_b() -> String {
    vendetta_protocol::worker_key(B, &inner()).unwrap()
}

fn listed_as(harness: &Arc<Mutex<Harness>>, key: &str) {
    harness.lock().agents[0]["conversation_key"] = json!(key);
}

fn live(router: &Router) -> Vec<&Topic> {
    router
        .state
        .topics
        .iter()
        .filter(|topic| !topic.deleted)
        .collect()
}

#[test]
fn a_conversation_listed_under_the_other_form_of_its_key_keeps_its_topic() {
    let (_directory, harness, mut router) = fixture("idle");
    // Relayed through A: B's conversation comes wrapped.
    harness.lock().fleet_id = Some(A.into());
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    assert_eq!(live(&router).len(), 1);
    // Relayed through B now: the same conversation comes unwrapped.
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    router.tick().unwrap();
    router.tick().unwrap();
    let topics = live(&router);
    assert_eq!(topics.len(), 1, "a second topic for one conversation");
    assert_eq!(topics[0].conversation_key, inner());
    assert!(harness.lock().deleted_topics.is_empty());
}

#[test]
fn two_topics_of_one_conversation_become_the_older_one() {
    let (_directory, harness, mut router) = fixture("idle");
    // As before this was so: the relay's id unknown, a second topic was made.
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    listed_as(&harness, &inner());
    router.tick().unwrap();
    assert_eq!(live(&router).len(), 2);
    let older = router.state.topics[0].destination.clone();
    let newer = router.state.topics[1].destination.clone().unwrap();
    // Its id known, the older takes the key and the newer's chat goes.
    harness.lock().fleet_id = Some(B.into());
    router.tick().unwrap();
    let topics = live(&router);
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].destination, older);
    assert_eq!(topics[0].conversation_key, inner());
    assert_eq!(harness.lock().deleted_topics, [newer]);
    // And it stays so.
    router.tick().unwrap();
    assert_eq!(live(&router).len(), 1);
}

/// The other order, as the coordinator's app held it (2026-12-12): the older
/// topic holds the key listed now, and the newer, made while the relay named
/// it wrapped, read exited beside it.
#[test]
fn two_topics_of_one_conversation_become_the_older_one_when_it_holds_the_listed_key() {
    let (directory, harness, mut router) = fixture("idle");
    listed_as(&harness, &inner());
    router.tick().unwrap();
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    assert_eq!(live(&router).len(), 2);
    let older = router.state.topics[0].destination.clone();
    let newer = router.state.topics[1].destination.clone().unwrap();
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    router.tick().unwrap();
    let topics = live(&router);
    assert_eq!(topics.len(), 1);
    assert_eq!(topics[0].destination, older);
    assert_eq!(topics[0].conversation_key, inner());
    assert_eq!(harness.lock().deleted_topics, std::slice::from_ref(&newer));
    // Relayed through another worker again, the older topic takes the wrapped
    // form back: the retired one, which held that form, goes, so no two
    // topics share a key, and no third is made.
    harness.lock().fleet_id = Some(A.into());
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    router.tick().unwrap();
    let topics = live(&router);
    assert_eq!(topics.len(), 1, "one topic for the conversation");
    assert_eq!(topics[0].destination, older);
    assert_eq!(topics[0].conversation_key, on_b());
    assert_eq!(router.state.topics.len(), 1);
    assert_eq!(harness.lock().deleted_topics, std::slice::from_ref(&newer));
    // The state saved then loads (the coordinator's app's did not, 2026-12-19).
    router.persist().unwrap();
    drop(router);
    let router = reopen(&directory, &harness);
    assert_eq!(router.state.topics.len(), 1);
    assert_eq!(router.state.topics[0].destination, older);
    assert_eq!(harness.lock().deleted_topics, [newer]);
}

/// A state saved holding retired twins, each sharing its key with the live
/// topic of its conversation, as the coordinator's app's held six: the twins
/// go as it loads, and the rest loads.
#[test]
fn retired_twins_sharing_a_live_topics_key_go_as_the_state_loads() {
    let (directory, harness, mut router) = fixture("idle");
    harness.lock().fleet_id = Some(A.into());
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    let live_destination = router.state.topics[0].destination.clone();
    let saved = serde_json::to_value(&router.state.topics[0]).unwrap();
    for thread in ["retired-a", "retired-b"] {
        let mut twin: Topic = serde_json::from_value(saved.clone()).unwrap();
        twin.destination.as_mut().unwrap().thread = Some(thread.into());
        twin.deleted = true;
        twin.superseded = true;
        twin.closed = true;
        router.state.topics.push(twin);
    }
    router.persist().unwrap();
    drop(router);
    let router = reopen(&directory, &harness);
    assert_eq!(router.state.topics.len(), 1);
    assert_eq!(router.state.topics[0].destination, live_destination);
    assert_eq!(router.state.topics[0].conversation_key, on_b());
}

/// B's final as the coordinator's app records it: read through worker B.
fn final_on_b(directory: &std::path::Path) -> vendetta_protocol::FinalReference {
    vendetta_protocol::FinalReference {
        conversation: inner(),
        worker: Some(B.into()),
        ..final_reference(directory, "delivered")
    }
}

#[test]
fn a_merged_topic_keeps_its_delivered_final_and_loads_again() {
    let (directory, harness, mut router) = fixture("idle");
    harness.lock().fleet_id = Some(A.into());
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    router.state.topics[0].final_reference = Some(final_on_b(directory.path()));
    router.persist().unwrap();
    // The relay moves to B: the topic takes B's own form of the key, and its
    // delivered final, read on B itself now, follows.
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    router.tick().unwrap();
    let topic = &router.state.topics[0];
    assert_eq!(topic.conversation_key, inner());
    let kept = topic.final_reference.clone().unwrap();
    assert_eq!(kept.worker, None);
    assert_eq!(kept.record_id, "delivered");
    drop(router);
    let router = reopen(&directory, &harness);
    assert_eq!(live(&router).len(), 1);
    assert_eq!(router.state.topics[0].final_reference, Some(kept));
}

#[test]
fn of_two_topics_of_one_conversation_the_retired_one_loads_again_too() {
    let (directory, harness, mut router) = fixture("idle");
    listed_as(&harness, &on_b());
    router.tick().unwrap();
    listed_as(&harness, &inner());
    router.tick().unwrap();
    assert_eq!(live(&router).len(), 2);
    // Each has delivered a final under its own form of the key.
    router.state.topics[0].final_reference = Some(final_on_b(directory.path()));
    router.state.topics[1].final_reference = Some(vendetta_protocol::FinalReference {
        conversation: inner(),
        ..final_reference(directory.path(), "newer")
    });
    router.persist().unwrap();
    harness.lock().fleet_id = Some(B.into());
    router.tick().unwrap();
    assert_eq!(live(&router).len(), 1);
    let retired = router
        .state
        .topics
        .iter()
        .find(|topic| topic.deleted)
        .unwrap();
    assert_eq!(retired.conversation_key, on_b());
    // Deleted, it keeps no final: no key it names can keep it from loading.
    assert!(retired.final_reference.is_none() && retired.cursor.is_none());
    drop(router);
    let router = reopen(&directory, &harness);
    assert_eq!(live(&router).len(), 1);
    assert_eq!(router.state.topics[0].conversation_key, inner());
}

/// The state as main at b7ed26560 wrote it after a merge: the topic took the
/// other form of the key and kept the final as the old form named it.
#[test]
fn a_state_whose_merged_topic_kept_its_old_final_loads() {
    let (directory, harness, mut router) = fixture("idle");
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    router.tick().unwrap();
    drop(router);
    let path = directory.path().join("state.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    state["topics"][0]["final_reference"] =
        serde_json::to_value(final_on_b(directory.path())).unwrap();
    fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
    let router = reopen(&directory, &harness);
    let topic = &router.state.topics[0];
    assert_eq!(topic.conversation_key, inner());
    let reference = topic.final_reference.as_ref().unwrap();
    assert_eq!(
        (reference.worker.as_deref(), reference.record_id.as_str()),
        (None, "delivered")
    );
}

/// A deletion of the conversation as another worker of the fleet names it.
fn deleted_as(router: &mut Router, harness: &Arc<Mutex<Harness>>, worker: &str) {
    let mut request = local_request(router, harness, DeletionState::Ready);
    let wrapped = |key: &str| vendetta_protocol::worker_key(worker, key).unwrap();
    request.conversation_key = wrapped(&request.conversation_key);
    request.process_key = wrapped(&request.process_key);
    harness.lock().deletions = vec![request];
}

fn own_process(harness: &Arc<Mutex<Harness>>) {
    harness.lock().agents[0]["process_key"] = json!(vendetta_protocol::serialized_key(
        "process",
        &["boot", "omp", "7", "1"]
    ));
}

#[test]
fn a_chat_bound_while_relayed_through_its_own_worker_goes_when_another_deletes_it() {
    let (_directory, harness, mut router) = platform_fixture("idle", true);
    // Relayed through B: B's conversation comes unwrapped, and its chat is so bound.
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    own_process(&harness);
    router.tick().unwrap();
    let chat = router.state.topics[0].destination.clone().unwrap();
    // Relayed through A now, which names what B deleted by its wrapped key.
    harness.lock().fleet_id = Some(A.into());
    deleted_as(&mut router, &harness, B);
    harness.lock().agents.clear();
    router.deletions_settled(false);
    router.tick().unwrap();
    assert_eq!(harness.lock().deletions[0].state, DeletionState::Deleted);
    assert_eq!(harness.lock().deleted_topics, [chat]);
}

#[test]
fn a_deletion_by_the_wrapped_key_never_takes_the_chat_of_an_agent_still_running() {
    let (directory, harness, mut router) = platform_fixture("idle", true);
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    own_process(&harness);
    router.tick().unwrap();
    // Listed unwrapped still, by the worker it runs on, to an app that restarted
    // and has met no wrapped key yet.
    drop(router);
    let mut router = reopen(&directory, &harness);
    deleted_as(&mut router, &harness, B);
    router.deletions_settled(false);
    router.tick().unwrap();
    assert_eq!(harness.lock().deletions[0].state, DeletionState::Blocked);
    assert!(harness.lock().deleted_topics.is_empty());
}

/// B's agent, its chat bound while relayed through B, is listed no more once
/// the relay is A, and B's history cannot be asked for now.
fn relay_moved_to_a(router: &mut Router, harness: &Arc<Mutex<Harness>>) {
    assert_eq!(router.state.topics[0].conversation_key, inner());
    let mut h = harness.lock();
    h.fleet_id = Some(A.into());
    h.agents.clear();
    h.history_answers = Some(0);
    h.calls.clear();
}

/// B answers again: its agent exited, as its history says.
fn exited_on_b(router: &Router, harness: &Arc<Mutex<Harness>>, mut entry: Value) {
    entry["id"] = json!("archive-b");
    entry["conversation_key"] = json!(on_b());
    entry["process_key"] = json!(router.state.topics[0].process_key);
    entry["exited"] = json!(true);
    let mut h = harness.lock();
    h.history_answers = None;
    h.history = vec![entry];
}

/// Every question about the exited agent named it as A does: by B's key.
fn asked_by_its_wrapped_key(harness: &Arc<Mutex<Harness>>) {
    let h = harness.lock();
    let asked = |name: &str, field: &str| -> Vec<Value> {
        let calls = h.calls.iter().filter(|(call, _)| call == name);
        calls.map(|(_, args)| args[field].clone()).collect()
    };
    let history = asked("list_history", "conversation_key");
    assert!(history.contains(&json!(on_b())), "{history:?}");
    assert!(!history.contains(&json!(inner())), "{history:?}");
    let gone = asked("process_gone", "process_key");
    let wrapped = |key: &Value| vendetta_protocol::worker_identity(key.as_str().unwrap()).is_some();
    assert!(gone.iter().all(wrapped), "{gone:?}");
}

#[test]
fn an_exited_agents_last_answer_is_read_on_its_worker_after_the_relay_moved() {
    for restarted in [false, true] {
        let (directory, harness, mut router) = fixture("idle");
        harness.lock().fleet_id = Some(B.into());
        listed_as(&harness, &inner());
        own_process(&harness);
        router.tick().unwrap();
        let entry = harness.lock().agents[0].clone();
        if restarted {
            drop(router);
            router = reopen(&directory, &harness);
        }
        relay_moved_to_a(&mut router, &harness);
        let _ = router.tick();
        assert!(!router.state.topics[0].closed, "B was not heard");
        asked_by_its_wrapped_key(&harness);
        exited_on_b(&router, &harness, entry);
        harness.lock().batches.insert(
            Some("baseline".into()),
            batch("end", &[("last", "LAST")], false),
        );
        router.tick().unwrap();
        assert_eq!(replies(&harness), ["LAST"]);
        assert!(router.state.topics[0].closed);
        assert_eq!(live(&router).len(), 1);
        drop(router);
        let mut router = reopen(&directory, &harness);
        router.tick().unwrap();
        assert_eq!(replies(&harness), ["LAST"]);
    }
}

#[test]
fn a_stop_under_way_is_settled_by_the_agents_own_worker_after_the_relay_moved() {
    let (_directory, harness, mut router) = platform_fixture("running", true);
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    own_process(&harness);
    router.tick().unwrap();
    let entry = harness.lock().agents[0].clone();
    harness.lock().close_stopping = true;
    update(&mut router, &harness, 10, "/stop", false);
    router.tick().unwrap();
    update(&mut router, &harness, 11, "waiting", false);
    router.tick().unwrap();
    relay_moved_to_a(&mut router, &harness);
    // What A says of a process it does not know.
    harness.lock().gone.0 = true;
    let _ = router.tick();
    assert!(matches!(
        router.state.topics[0].pending,
        Some(Pending::Terminate { .. })
    ));
    asked_by_its_wrapped_key(&harness);
    assert_eq!(router.held_prompts[&on_b()].len(), 1);
    exited_on_b(&router, &harness, entry);
    let _ = router.tick();
    let said = sent_text(&harness);
    let confirmed = said
        .iter()
        .filter(|said| said.contains("Agent exit confirmed"));
    assert_eq!(confirmed.count(), 1, "{said:?}");
}

#[test]
fn a_deletion_by_the_wrapped_key_that_waited_for_a_stop_goes_once_the_agent_exits() {
    let (_directory, harness, mut router) = platform_fixture("running", true);
    // With the worker's events, only what changed is looked at again.
    let inbox = Arc::new(crate::inbox::Inbox::default());
    router.set_inbox(inbox.clone());
    harness.lock().fleet_id = Some(B.into());
    listed_as(&harness, &inner());
    own_process(&harness);
    router.tick().unwrap();
    let chat = router.state.topics[0].destination.clone().unwrap();
    harness.lock().close_stopping = true;
    update(&mut router, &harness, 10, "/stop", false);
    router.tick().unwrap();
    deleted_as(&mut router, &harness, B);
    router.deletions_settled(false);
    let _ = router.tick();
    assert!(harness.lock().deleted_topics.is_empty());
    // Gone from the listing, its exit is not proven yet: the request settles
    // as blocked by the stop, and nothing looks at it again on its own.
    harness.lock().agents.clear();
    harness.lock().history.clear();
    inbox.push(vendetta_protocol::Event::Agents);
    for _ in 0..2 {
        let _ = router.tick();
    }
    assert!(harness.lock().deleted_topics.is_empty());
    harness.lock().gone.0 = true;
    for _ in 0..3 {
        let _ = router.tick();
    }
    assert_eq!(harness.lock().deleted_topics, [chat]);
}
