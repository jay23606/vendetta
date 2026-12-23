//! The coordinator's own app and Delete: its relayed connection declares
//! which of its chats are bound (`coordinator-app`'s `bound_topics`), so a
//! Delete through the worker it is relayed to deletes its chat too, another
//! worker's agent as well as that worker's own. A stand-in app, supervised by
//! the coordinator as its `app` plugin, answers for a chat of each. Deleted while
//! that app is away, their chats go once it is back, through the worker it is on.

use super::*;
use std::os::unix::net::UnixStream;

/// The stand-in plugin the coordinator supervises: each connection to
/// `argv[1]` becomes one of the plugin's own to the coordinator, so the test
/// speaks as the coordinator's app. Ends when its stdin closes.
const BRIDGE: &str = r#"
import os, socket, sys, threading
target = os.environ["VENDETTA_CONTROL_SOCKET"]
server = socket.socket(socket.AF_UNIX)
server.bind(sys.argv[1])
server.listen()
def pump(a, b):
    try:
        while True:
            data = a.recv(65536)
            if not data:
                break
            b.sendall(data)
    except OSError:
        pass
    for s in (a, b):
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
def accept():
    while True:
        client, _ = server.accept()
        upstream = socket.socket(socket.AF_UNIX)
        upstream.connect(target)
        threading.Thread(target=pump, args=(client, upstream), daemon=True).start()
        threading.Thread(target=pump, args=(upstream, client), daemon=True).start()
threading.Thread(target=accept, daemon=True).start()
sys.stdin.read()
os._exit(0)
"#;

/// The coordinator's app's chats: `(conversation_key, process_key, thread)`.
type Chats = Arc<Mutex<Vec<(String, String, String)>>>;

/// A connection of the coordinator's app, through the coordinator to the
/// worker it is relayed to.
fn connect(socket: &std::path::Path) -> vendetta_protocol_rt::Client {
    wait(
        || "the coordinator relays its app".into(),
        || {
            UnixStream::connect(socket).ok()?;
            vendetta_protocol_rt::Client::connect(socket, "app").ok()
        },
    )
}

/// A connection declaring `coordinator-app`'s `bound_topics`, as the app's
/// router service does.
fn serve_bound_topics(socket: &std::path::Path) -> vendetta_protocol_rt::Client {
    let client = connect(socket);
    client
        .subscribe(&[vendetta_protocol::Topic::ServiceCalls])
        .unwrap();
    client
        .call(
            "set_services",
            json!({"services": [{"name": "coordinator-app", "methods": [
                {"name": "bound_topics", "callers": ["owner"], "deadline_ms": 5000, "max_calls": 4}
            ]}]}),
        )
        .unwrap();
    client
}

fn answer_calls(client: &vendetta_protocol_rt::Client, chats: &Chats) {
    let Ok(Some(vendetta_protocol::Event::ServiceCall { call, service })) =
        client.next_event(Duration::from_millis(100))
    else {
        return;
    };
    assert_eq!(service, "coordinator-app");
    let taken = client.call("service_take", json!({"call": call})).unwrap();
    let args = &taken["args"];
    let topics: Vec<Value> = chats
        .lock()
        .unwrap()
        .iter()
        .filter(|(conversation, process, _)| {
            args["conversation_key"] == conversation.as_str()
                && args["process_key"]
                    .as_str()
                    .is_none_or(|asked| asked == process)
        })
        .map(|(_, process, thread)| {
            json!({"account": "native", "owner": "owner",
                "destination": {"channel": "owner", "thread": thread},
                "platform": "app", "name": "Chat", "process_key": process})
        })
        .collect();
    client
        .call(
            "service_reply",
            json!({"call": call, "result": {"topics": topics}}),
        )
        .unwrap();
}

#[test]
fn the_coordinators_app_chat_of_a_deleted_agent_is_deleted_on_its_worker() {
    let scratch = vendetta_layers_testing::tempdir().unwrap();
    let (bridge, socket) = (
        scratch.path().join("bridge.py"),
        scratch.path().join("app.sock"),
    );
    std::fs::write(&bridge, BRIDGE).unwrap();
    let coordinator = Coordinator::start(&format!(
        "[plugins.app]\ncommand = [\"python3\", {:?}, {:?}]\n",
        bridge.to_str().unwrap(),
        socket.to_str().unwrap()
    ));
    let (a, b) = (Worker::start("a", ""), Worker::start("b", ""));
    // A, enrolled first, is the Master's worker: the app is relayed to it.
    a.join(&coordinator, "a");
    let b_id = b.join(&coordinator, "b");

    let chats: Chats = Arc::default();
    let app = connect(&socket);
    let stop = Arc::new(AtomicBool::new(false));
    let answering = {
        let (chats, stop) = (chats.clone(), stop.clone());
        let socket = socket.clone();
        // Its own connection, as the router's service is apart from the router.
        let service = serve_bound_topics(&socket);
        thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                answer_calls(&service, &chats);
            }
        })
    };
    // The worker lists it as a service it asks.
    wait(
        || "A lists the coordinator's app's service".into(),
        || {
            a.call("services", json!({}))["services"]
                .as_array()?
                .iter()
                .any(|service| service["name"] == "coordinator-app")
                .then_some(())
        },
    );

    // An agent on B and one on A, each with a chat in the coordinator's app.
    let project = b.0.dir.join("b-project");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    let theirs = b.0.start_agent(&project, "app-delete-b");
    let ours = a.0.start_agent(&a.0.dir, "app-delete-a");
    let listed = |worker: Option<&str>, pid: u32| {
        let found = a.call("list_agents", json!({}))["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|listed| match worker {
                Some(id) => listed["worker"]["id"] == id && listed["worker"]["pid"] == pid,
                None => listed["worker"].is_null() && listed["pid"] == pid,
            })
            .cloned()?;
        (found["state"] == "idle").then_some(found)
    };
    let on_b = wait(
        || "A lists B's agent idle".into(),
        || listed(Some(&b_id), theirs.pid),
    );
    let on_a = wait(
        || "A lists its agent idle".into(),
        || listed(None, ours.pid),
    );
    for (agent, thread) in [(&on_b, "t1"), (&on_a, "t2")] {
        chats.lock().unwrap().push((
            agent["conversation_key"].as_str().unwrap().to_owned(),
            agent["process_key"].as_str().unwrap().to_owned(),
            thread.to_owned(),
        ));
    }

    // Deleted from the coordinator's app, as its Delete asks A.
    for (agent, thread) in [(&on_b, "t1"), (&on_a, "t2")] {
        let conversation = agent["conversation_key"].as_str().unwrap();
        let deleted = app
            .call("delete_agent", json!({"agent": conversation}))
            .unwrap_or_else(|error| panic!("deleting {thread}: {error:#}"));
        assert_eq!(deleted["deleted"], true, "{deleted}");
        assert_eq!(deleted["topics"], 1, "{deleted}");
        // A's journal holds its chat's deletion, for its router alone.
        let requests = app.call("deletions_list", json!({})).unwrap();
        let request = requests["requests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|request| request["conversation_key"] == conversation)
            .unwrap_or_else(|| panic!("{requests}"))
            .clone();
        assert_eq!(request["topics"].as_array().unwrap().len(), 1, "{request}");
        let topic = &request["topics"][0];
        assert_eq!(topic["service"], "coordinator-app", "{request}");
        assert_eq!(topic["destination"]["thread"], thread, "{request}");
        assert_eq!(request["process_exited"], true, "{request}");
        assert_eq!(request["state"], "ready", "{request}");
    }
    assert!(!theirs.alive() && !ours.alive());

    // Deleted on B itself, as its chooser or auto-delete does: B tells the
    // coordinator, and A deletes the app's chat as well.
    let other = b.0.start_agent(&project, "app-delete-b2");
    let on_b = wait(
        || "A lists B's second agent idle".into(),
        || listed(Some(&b_id), other.pid),
    );
    let conversation = on_b["conversation_key"].as_str().unwrap().to_owned();
    chats.lock().unwrap().push((
        conversation.clone(),
        on_b["process_key"].as_str().unwrap().to_owned(),
        "t3".into(),
    ));
    let own = vendetta_protocol::worker_identity(&conversation)
        .unwrap()
        .1
        .to_owned();
    let deleted = b.owner("delete_agent", json!({"agent": own}));
    assert_eq!(deleted["deleted"], true, "{deleted}");
    let request = wait(
        || "A's journal holds the app's chat of B's deletion".into(),
        || {
            app.call("deletions_list", json!({})).unwrap()["requests"]
                .as_array()?
                .iter()
                .find(|request| request["conversation_key"] == conversation.as_str())
                .cloned()
        },
    );
    assert_eq!(
        request["topics"][0]["service"], "coordinator-app",
        "{request}"
    );
    assert_eq!(
        request["topics"][0]["destination"]["thread"], "t3",
        "{request}"
    );
    stop.store(true, Ordering::Release);
    answering.join().unwrap();
}

#[test]
fn chats_of_agents_deleted_while_the_coordinators_app_is_away_go_once_it_is_back() {
    let scratch = vendetta_layers_testing::tempdir().unwrap();
    let (bridge, socket) = (
        scratch.path().join("bridge.py"),
        scratch.path().join("app.sock"),
    );
    std::fs::write(&bridge, BRIDGE).unwrap();
    let coordinator = Coordinator::start(&format!(
        "[plugins.app]\ncommand = [\"python3\", {:?}, {:?}]\n",
        bridge.to_str().unwrap(),
        socket.to_str().unwrap()
    ));
    let (a, b) = (Worker::start("a", ""), Worker::start("b", ""));
    // The app is relayed to A, once it connects.
    let a_id = a.join(&coordinator, "a");
    let b_id = b.join(&coordinator, "b");
    let project = b.0.dir.join("b-project");
    std::fs::create_dir_all(project.join(".git")).unwrap();

    // One deleted on B and one on A, the worker the app is relayed to.
    let chats: Chats = Arc::default();
    let mut gone = Vec::new();
    for (worker, id, folder, thread) in [
        (&b, &b_id, project.as_path(), "t1"),
        (&a, &a_id, a.0.dir.as_path(), "t2"),
    ] {
        let agent = worker.0.start_agent(folder, &format!("app-away-{thread}"));
        let listed = wait(
            || format!("the agent of {thread} listed idle"),
            || {
                worker.call("list_agents", json!({}))["agents"]
                    .as_array()?
                    .iter()
                    .find(|listed| listed["worker"].is_null() && listed["pid"] == agent.pid)
                    .filter(|listed| listed["state"] == "idle")
                    .cloned()
            },
        );
        let own = listed["conversation_key"].as_str().unwrap();
        // As the app relayed through A bound them: A's own unwrapped.
        let seen = |key: &Value| {
            let key = key.as_str().unwrap();
            match thread {
                "t1" => vendetta_protocol::worker_key(id, key).unwrap(),
                _ => key.to_owned(),
            }
        };
        let conversation = seen(&listed["conversation_key"]);
        chats.lock().unwrap().push((
            conversation.clone(),
            seen(&listed["process_key"]),
            thread.to_owned(),
        ));
        let deleted = worker.owner("delete_agent", json!({"agent": own}));
        assert_eq!(deleted["deleted"], true, "{deleted}");
        gone.push((conversation, thread));
    }

    // The app comes back, its chats of both with it.
    let app = connect(&socket);
    let service = serve_bound_topics(&socket);
    let requests = wait(
        || "A's journal holds the app's chats of both deletions".into(),
        || {
            answer_calls(&service, &chats);
            let listed = app.call("deletions_list", json!({})).unwrap();
            gone.iter()
                .map(|(conversation, _)| {
                    // A's own delete made one of no chat, as the app was away.
                    listed["requests"]
                        .as_array()?
                        .iter()
                        .find(|request| {
                            request["conversation_key"] == conversation.as_str()
                                && request["topics"][0].is_object()
                        })
                        .cloned()
                })
                .collect::<Option<Vec<_>>>()
        },
    );
    for (request, (_, thread)) in requests.iter().zip(&gone) {
        assert_eq!(
            request["topics"][0]["service"], "coordinator-app",
            "{request}"
        );
        assert_eq!(
            request["topics"][0]["destination"]["thread"], *thread,
            "{request}"
        );
        assert_eq!(request["state"], "ready", "{request}");
    }
}

#[test]
fn chats_go_through_the_worker_the_app_is_on_though_the_masters_links_later() {
    let scratch = vendetta_layers_testing::tempdir().unwrap();
    let (bridge, socket) = (
        scratch.path().join("bridge.py"),
        scratch.path().join("app.sock"),
    );
    std::fs::write(&bridge, BRIDGE).unwrap();
    let coordinator = Coordinator::start(&format!(
        "master_worker = \"a\"\n[plugins.app]\ncommand = [\"python3\", {:?}, {:?}]\n",
        bridge.to_str().unwrap(),
        socket.to_str().unwrap()
    ));
    let (a, b) = (Worker::start("a", ""), Worker::start("b", ""));
    // B links first, so the app is relayed to it, and stays there as the
    // Master's worker, which a new connection would go to, links.
    b.join(&coordinator, "b");
    let app = connect(&socket);
    let service = serve_bound_topics(&socket);
    let a_id = a.join(&coordinator, "a");

    let agent = a.0.start_agent(&a.0.dir, "app-delete-late");
    let listed = wait(
        || "A lists its agent idle".into(),
        || {
            a.call("list_agents", json!({}))["agents"]
                .as_array()?
                .iter()
                .find(|listed| listed["worker"].is_null() && listed["pid"] == agent.pid)
                .filter(|listed| listed["state"] == "idle")
                .cloned()
        },
    );
    let seen =
        |name: &str| vendetta_protocol::worker_key(&a_id, listed[name].as_str().unwrap()).unwrap();
    let conversation = seen("conversation_key");
    let chats: Chats = Arc::default();
    chats
        .lock()
        .unwrap()
        .push((conversation.clone(), seen("process_key"), "t1".into()));
    let deleted = a.owner("delete_agent", json!({"agent": listed["conversation_key"]}));
    assert_eq!(deleted["deleted"], true, "{deleted}");
    let request = wait(
        || "B's journal holds the app's chat of A's deletion".into(),
        || {
            answer_calls(&service, &chats);
            app.call("deletions_list", json!({})).unwrap()["requests"]
                .as_array()?
                .iter()
                .find(|request| request["conversation_key"] == conversation.as_str())
                .cloned()
        },
    );
    assert_eq!(
        request["topics"][0]["service"], "coordinator-app",
        "{request}"
    );
}
