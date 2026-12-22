//! Which chat a conversation link opens, wherever it was written and wherever
//! this app is.
use super::*;
use vendetta_protocol::reference::{conversation_hash, key_hash, link};

const ARCH: &str = "00112233aabbccdd";
const OTHER: &str = "57d7de7dc0f986f4";

fn own() -> String {
    vendetta_protocol::serialized_key("conversation", &["claude", "session"])
}

fn boxed() -> String {
    vendetta_protocol::sandbox_key("shop", &own()).unwrap()
}

fn on(worker: &str, key: &str) -> String {
    vendetta_protocol::worker_key(worker, key).unwrap()
}

fn bound(topic: &str, key: &str) -> BoundChat {
    BoundChat {
        topic: topic.to_owned(),
        conversation_key: key.to_owned(),
        ..Default::default()
    }
}

/// An app whose chats are of the conversations `keys`, with a chat to read
/// links in: what each of `links` in one of its messages opens.
fn opened(worker: Option<&str>, keys: &[&str], hashes: &[String]) -> Vec<Option<usize>> {
    let (_directory, hub, mut app) = hub();
    let group = app.create_group("shop", "shop").unwrap();
    let mut chat = |name: &str| app.create(name, Some(&group)).unwrap().thread.unwrap();
    let reader = chat("✓ shop / CEO");
    let chats: Vec<String> = keys.iter().map(|_| chat("✓ shop / CTO")).collect();
    let mut state = hub.lock();
    state.worker_id = worker.map(str::to_owned);
    state.set_chats(
        chats
            .iter()
            .zip(keys)
            .map(|(chat, key)| bound(chat, key))
            .collect(),
    );
    let mut message = wire::Message::new(
        "1".into(),
        Some(reader),
        wire::Sender::Agent,
        1,
        wire::Kind::Text,
        String::new(),
    );
    message.refs = hashes
        .iter()
        .map(|hash| wire::Ref {
            link: link(hash, None),
            topic: None,
            anchor: None,
        })
        .collect();
    state.link_refs(&mut message);
    message
        .refs
        .iter()
        .map(|reference| {
            let topic = reference.topic.as_ref()?;
            Some(chats.iter().position(|chat| chat == topic).unwrap())
        })
        .collect()
}

/// Links as each place that sees the conversation writes them now, and as
/// it wrote them before links read the same everywhere.
fn written(keys: &[&str]) -> Vec<String> {
    keys.iter()
        .flat_map(|key| [conversation_hash(key), key_hash(key)])
        .collect()
}

#[test]
fn a_sandboxs_link_opens_on_its_host_and_from_every_other_place() {
    let (own, boxed) = (own(), boxed());
    let fleet = on(ARCH, &boxed);
    let links = written(&[&own, &boxed, &fleet]);
    // On the host, on the coordinator, and on another worker.
    for (worker, key) in [(Some(ARCH), &boxed), (Some(OTHER), &fleet), (None, &fleet)] {
        assert_eq!(opened(worker, &[key], &links), [Some(0); 6], "{key}");
    }
    // A host that knows no coordinator: all but the coordinator's old link.
    let alone = opened(None, &[&boxed], &links);
    assert_eq!(alone[..5], [Some(0); 5]);
    assert_eq!(alone[5], None);
}

#[test]
fn a_hosts_own_agents_link_opens_on_the_coordinator_and_other_workers() {
    let own = own();
    let fleet = on(ARCH, &own);
    let links = written(&[&own, &fleet]);
    for (worker, key) in [(Some(ARCH), &own), (Some(OTHER), &fleet), (None, &fleet)] {
        assert_eq!(opened(worker, &[key], &links), [Some(0); 4], "{key}");
    }
}

#[test]
fn a_shared_agents_links_open_for_the_person_it_is_shared_with() {
    let boxed = boxed();
    let theirs = vendetta_protocol::peer_key("georgi", &boxed).unwrap();
    let links = written(&[&own(), &boxed, &theirs]);
    assert_eq!(opened(None, &[&theirs], &links), [Some(0); 6]);
}

#[test]
fn a_link_to_a_conversation_not_listed_here_opens_nothing() {
    let private = vendetta_protocol::serialized_key("conversation", &["claude", "private"]);
    let same_session = vendetta_protocol::serialized_key("conversation", &["codex", "session"]);
    let links = written(&[&private, &same_session]);
    assert_eq!(opened(Some(ARCH), &[&boxed()], &links), [None; 4]);
}

/// A session held at two places, as after a move, keeps a chat of each: a
/// link opens the live one, and team places and senders stay with their own.
#[test]
fn of_two_chats_of_one_session_the_live_one_opens() {
    let (_directory, hub, mut app) = hub();
    let group = app.create_group("shop", "shop").unwrap();
    let mut chat = |name: &str| app.create(name, Some(&group)).unwrap().thread.unwrap();
    let (ended, live) = (chat("■ shop / CTO"), chat("▶ shop / CTO"));
    let mut state = hub.lock();
    state.set_chats(vec![bound(&ended, &own()), bound(&live, &boxed())]);
    let hash = conversation_hash(&own());
    assert_eq!(state.linked_chat(&hash, Some(&ended)), Some(&live));
    let sender = |key: &str| {
        let origin = crate::PromptOrigin {
            kind: wire::OriginKind::Agent,
            name: None,
            conversation_key: Some(key.to_owned()),
            via: None,
        };
        state.wire_origin(&origin).topic
    };
    assert_eq!(sender(&own()), Some(ended.clone()));
    assert_eq!(sender(&boxed()), Some(live.clone()));
    let shown = |chat: &str| state.wire_topic(state.topic(chat).unwrap());
    assert_eq!(shown(&ended).conversation, shown(&live).conversation);
    assert_ne!(shown(&ended).fleet_key, shown(&live).fleet_key);
}

/// Two chats of one session on `ARCH`, the host's and its sandbox's, and the
/// Master's, on an app that knows the workers `known`.
fn copies(known: &[&str]) -> (tempfile::TempDir, Arc<Hub>, [String; 3]) {
    let (directory, hub, mut app) = hub();
    let group = app.create_group("shop", "shop").unwrap();
    let mut chat = |name: &str| app.create(name, Some(&group)).unwrap().thread.unwrap();
    let chats = [
        chat("▶ shop / CTO"),
        chat("■ shop / CTO"),
        chat("▶ shop / CEO"),
    ];
    let master = vendetta_protocol::serialized_key("conversation", &["claude", "master"]);
    let mut state = hub.lock();
    let ids: Vec<String> = known.iter().map(|id| (*id).to_owned()).collect();
    state.set_worker_names(ids.clone(), ids);
    state.set_chats(vec![
        bound(&chats[0], &on(ARCH, &own())),
        BoundChat {
            sandbox: Some(wire::AgentSandbox {
                name: "shop".into(),
                state: wire::SandboxState::Running,
            }),
            ..bound(&chats[1], &on(ARCH, &boxed()))
        },
        BoundChat {
            master: true,
            ..bound(&chats[2], &on(OTHER, &master))
        },
    ]);
    drop(state);
    (directory, hub, chats)
}

#[test]
fn a_removed_workers_chat_is_opened_by_no_link() {
    let hash = conversation_hash(&own());
    let (_directory, hub, _) = copies(&[OTHER]);
    assert_eq!(hub.lock().linked_chat(&hash, None), None);
    // One listed copy opens, though the removed worker's still reads live.
    let (_directory, hub, [live, ended, _]) = copies(&[OTHER, ARCH]);
    let mut state = hub.lock();
    assert_eq!(state.linked_chat(&hash, None), Some(&live));
    state.set_chats(vec![
        bound(&live, &on(ARCH, &own())),
        bound(&ended, &on(OTHER, &boxed())),
    ]);
    state.set_worker_names(vec![OTHER.into()], vec![OTHER.into()]);
    assert_eq!(state.linked_chat(&hash, None), Some(&ended));
    // Nor is a deleted chat.
    state.persisted.topics.get_mut(&ended).unwrap().deleted = true;
    assert_eq!(state.linked_chat(&hash, None), None);
}

#[test]
fn a_member_shows_under_its_own_manager_never_the_managers_copy() {
    let (_directory, hub, [host, boxed_chat, member]) = copies(&[ARCH, OTHER]);
    let mut state = hub.lock();
    let mut managed = |managers: &[String], chats: &[(&str, String)]| {
        let mut bound: Vec<BoundChat> = chats.iter().map(|(chat, key)| bound(chat, key)).collect();
        bound.push(BoundChat {
            managers: managers.to_vec(),
            ..self::bound(&member, "member")
        });
        state.set_chats(bound);
        state.wire_topic(state.topic(&member).unwrap()).managers
    };
    let both = [(&*host, own()), (&*boxed_chat, boxed())];
    assert_eq!(managed(&[own()], &both), std::slice::from_ref(&host));
    assert_eq!(
        managed(&[boxed()], &both),
        std::slice::from_ref(&boxed_chat)
    );
    assert!(managed(&[boxed()], &both[..1]).is_empty());
}

/// The Master acts on whom the owner looks at: one of two copies is named
/// apart, by its key as the Master's worker lists it and by its place.
#[test]
fn looking_at_a_copy_names_that_copy_to_the_master() {
    let (_directory, hub, [host, boxed_chat, master]) = copies(&[ARCH, OTHER]);
    let mut state = hub.lock();
    let mut marker = |looking_at: String| {
        state.set_command(1, true, Some(looking_at));
        state.command_marker(1, None).unwrap()
    };
    let told = |hash: String, place: &str| {
        format!(
            " Looking at \"CTO\" ({}), the copy {place}.]",
            link(&hash, None)
        )
    };
    let (host_key, boxed_key) = (on(ARCH, &own()), on(ARCH, &boxed()));
    let said = marker(key_hash(&host_key));
    assert!(
        said.ends_with(&told(
            key_hash(&host_key),
            &format!("in no sandbox on worker \"{ARCH}\"")
        )),
        "{said}"
    );
    let said = marker(key_hash(&boxed_key));
    assert!(
        said.ends_with(&told(
            key_hash(&boxed_key),
            &format!("in sandbox \"shop\" on worker \"{ARCH}\"")
        )),
        "{said}"
    );
    // A Master on the same worker lists them without the worker's id.
    let nearby = vendetta_protocol::serialized_key("conversation", &["claude", "near"]);
    state.set_chats(vec![
        bound(&host, &host_key),
        bound(&boxed_chat, &boxed_key),
        BoundChat {
            master: true,
            ..bound(&master, &on(ARCH, &nearby))
        },
    ]);
    let said = state.command_marker(1, None).unwrap();
    assert!(said.contains(&link(&key_hash(&boxed()), None)), "{said}");
    // With one chat of the session, the link every place writes.
    state.set_chats(vec![bound(&boxed_chat, &boxed_key)]);
    let said = state.command_marker(1, None).unwrap();
    let plain = format!("({}).]", link(&conversation_hash(&own()), None));
    assert!(said.ends_with(&plain), "{said}");
}
