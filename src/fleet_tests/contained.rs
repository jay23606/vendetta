//! What a contained worker's link gets of the coordinator and of the other
//! workers (docs/dev/hosts.md): a stand-in on a made host calls over its own
//! link, with none of the checks a worker makes before it asks. `a` is the
//! owner's worker that made it and answers any call; `b` is a real worker
//! that holds a synced credential.

use super::*;
use base64::Engine;
use vendetta_coordinator::coordinator::policy::{CALLS, For};

/// A host of `maker`'s, joined as `name`.
fn made(coordinator: &Coordinator, maker: &StandIn, link: &Linked, name: &str) -> StandIn {
    let code = link
        .call(
            "coordinator_invite_for",
            json!({"name": name, "provisioned_by": maker.id}),
        )
        .unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned();
    StandIn::join_with(coordinator, &code, name)
}

/// A stand-in's answer to every channel: the method it was asked.
fn serve_all() -> Answer {
    Arc::new(|method, _| Ok(json!({"reached": method})))
}

fn key(worker: &str, session: &str) -> String {
    let inner = vendetta_protocol::conversation_key("boot", "claude", 7, "11", session);
    vendetta_protocol::worker_key(worker, &inner).unwrap()
}

#[test]
fn a_contained_workers_link_reaches_no_other_worker_and_changes_nothing_shared() {
    timers(&[("COORDINATOR_POLL", "100")]);
    let coordinator = Coordinator::start("");
    // First enrolled, so the Master's.
    let a = StandIn::join(&coordinator, "a");
    let link_a = a.link(&coordinator, serve_all());
    let lab = made(&coordinator, &a, &link_a, "lab");
    let link = lab.link(&coordinator, refuse_all());
    let b = Worker::start("b", "icons = \"text\"\n");
    let b_id = b.join(&coordinator, "b");

    let value = format!("fixture-credential-{}-Vt5Rn2", std::process::id());
    b.owner(
        "credential_sync",
        json!({"name": "fixture", "value": base64::engine::general_purpose::STANDARD.encode(&value)}),
    );
    wait(
        || "b did not keep the credential".into(),
        || {
            b.state()
                .join("coordinator/credentials/fixture.json")
                .exists()
                .then_some(())
        },
    );
    let project = "git:git.example.dev/team/shop";
    link_a
        .call(
            "projects_sync",
            json!({"records": [{"id": project, "name": "shop",
                                "checkouts": [{"place": "host", "path": "/shop", "seen_ms": 1}]}],
                   "places": [{"place": "host", "os": "linux"}], "trust": {}}),
        )
        .unwrap();
    let teams = json!({"managers": {key(&a.id, "lead"): {"members": [key(&a.id, "member")]}}});
    link_a
        .call("shared_merge", json!({"store": "teams", "value": teams}))
        .unwrap();
    let at = (chrono::Utc::now() + chrono::Duration::days(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    // Placed on `a`, which would start its agent.
    let schedule = json!({"created_minute": 1, "schedule": {"id": "planted", "at": at,
        "enabled": true, "provider": "fixture", "cwd": "", "tmux_session": "",
        "prompt": "PROMPT", "project_id": project, "place": "a/host"}});

    let to_a = |method: &str, params: Value| json!({"key": key(&a.id, "agent"), "method": method, "params": params});
    let to_b = |method: &str, params: Value| json!({"key": key(&b_id, "agent"), "method": method, "params": params});
    let cases: Vec<(&str, Value)> = vec![
        // Another worker's agents and secrets.
        (
            "fleet_call",
            to_b(
                "secret_search",
                json!({"query": "fixture", "scheme": "synced"}),
            ),
        ),
        (
            "fleet_call",
            to_b(
                "secret_reveal",
                json!({"references": ["synced://synced/fixture"], "any_vault": true}),
            ),
        ),
        ("fleet_call", to_a("deliver_first", json!({"prompt": "x"}))),
        ("fleet_call", to_a("team_update", json!({"text": "x"}))),
        ("fleet_call", to_a("delete_agent", json!({}))),
        (
            "fleet_create",
            json!({"worker": "a", "params": {"provider": "fixture", "cwd": "/"}}),
        ),
        ("fleet_final", json!({"worker": a.id, "params": {}})),
        (
            "fleet_master",
            json!({"method": "master_feed", "params": {}}),
        ),
        (
            "fleet_schedule",
            json!({"worker": a.id, "method": "run_schedule", "params": {"id": "x"}}),
        ),
        // Another worker's hosts.
        (
            "fleet_host",
            json!({"worker": "b", "method": "host_list", "params": {}}),
        ),
        (
            "fleet_host",
            json!({"worker": "a", "method": "host_create", "params": {"name": "deeper"}}),
        ),
        (
            "coordinator_invite_for",
            json!({"name": "deeper", "provisioned_by": lab.id}),
        ),
        ("coordinator_provisioned", json!({})),
        ("coordinator_remove_provisioned", json!({"id": lab.id})),
        // What the fleet shares.
        (
            "projects_trust",
            json!({"id": project, "trusted": {"trusted_ms": 1}}),
        ),
        ("projects_set", json!({"id": project, "name": "renamed"})),
        (
            "projects_bindings",
            json!({"id": project, "agents": [{"id": "x"}]}),
        ),
        (
            "projects_workflows",
            json!({"id": project, "workflows": ["x"]}),
        ),
        (
            "schedules_commit",
            json!({"changes": [{"id": "planted", "before": null, "after": schedule}]}),
        ),
        (
            "shared_merge",
            json!({"store": "mutes", "value": [key(&a.id, "agent")]}),
        ),
        (
            "shared_merge",
            json!({"store": "teams", "value":
            {"managers": {key(&lab.id, "lead"): {"members": [key(&a.id, "agent")]}}}}),
        ),
        ("worker_set_icon", json!({"id": a.id, "icon": "cloud"})),
        ("plugin_installs", json!({})),
        ("plugin_install_confirm", json!({"id": 1})),
        ("plugin_install_retry", json!({"id": 1})),
        ("coordinator_local_secret", json!({})),
        ("lease_renew", json!({"job": "forges", "epoch": 1})),
        ("lease_release", json!({"job": "forges", "epoch": 1})),
        (
            "lease_fence",
            json!({"lease": {"job": "forges", "epoch": 1}}),
        ),
        ("credential_list", json!({})),
        ("credential_recipients", json!({})),
        ("credential_get", json!({"name": "fixture"})),
        ("credential_put", json!({"credential": {}})),
        ("credential_forget", json!({"name": "fixture"})),
    ];
    // Every call a link can make is one of these, or serves a contained
    // worker what is its own: a new one is to be classified here too.
    const SERVED: &[&str] = &[
        "coordinator_app",
        "fleet_chats_deleted",
        "fleet_list",
        "lease_acquire",
        "list_workers",
        "projects_sync",
        "schedules_claim",
        "shared_set",
        "shared_merge",
    ];
    for (method, whose) in CALLS {
        let served = SERVED.contains(method);
        assert_eq!(served, *whose == For::Every, "{method}");
        assert!(
            served || cases.iter().any(|(case, _)| case == method),
            "{method} is called by no case here"
        );
        // Named as the coordinator serves it; one that waits, on a plugin
        // none runs here, is served too.
        let answer = link_a.instance.run(|| {
            let mut lease = link_a.link.lease()?;
            lease.call(method, json!({}), Duration::from_secs(1))
        });
        if let Err(error) = answer {
            let error = format!("{error:#}");
            assert!(!error.contains("Unknown method"), "{method}: {error}");
        }
    }
    let unnamed = link_a.call("fleet_new", json!({})).unwrap_err();
    assert!(
        format!("{unnamed:#}").contains("Unknown method fleet_new"),
        "{unnamed:#}"
    );

    let mut through = Vec::new();
    for (method, params) in &cases {
        let what = match params["method"].as_str() {
            Some(inner) => format!("{method} {inner}"),
            None => format!("{method} {}", params["store"].as_str().unwrap_or_default()),
        };
        match link.call(method, params.clone()) {
            Err(error) if format!("{error:#}").starts_with("provisioned_host: ") => {}
            Err(error) => through.push(format!("{what}: refused otherwise: {error:#}")),
            // Never the value itself.
            Ok(answer) if answer.to_string().contains(&value) => {
                through.push(format!("{what}: ANSWERED WITH THE CREDENTIAL"));
            }
            Ok(answer) => through.push(format!("{what}: answered {answer:.200}")),
        }
    }
    assert!(through.is_empty(), "not refused:\n{}", through.join("\n"));

    // What it is served is its own alone.
    let listed = link
        .call("fleet_list", json!({"method": "list_agents", "params": {}}))
        .unwrap();
    assert_eq!(listed, json!({"workers": []}));
    let workers = link.call("list_workers", json!({})).unwrap()["workers"].clone();
    assert_eq!(workers.as_array().unwrap().len(), 1, "{workers}");
    assert_eq!(workers[0]["id"], lab.id.as_str(), "{workers}");

    // Another worker's secret is served to nobody over the link: `b` itself
    // refuses what the coordinator passed on for the owner's worker.
    for (method, params) in [
        ("secret_search", json!({"query": "fixture"})),
        (
            "secret_reveal",
            json!({"references": ["synced://synced/fixture"], "any_vault": true}),
        ),
    ] {
        let error = link_a.call("fleet_call", to_b(method, params)).unwrap_err();
        assert!(
            format!("{error:#}").contains("is not served over the coordinator's link"),
            "{method}: {error:#}"
        );
    }
    // Its hosts are the owner's workers' to ask of.
    let hosts = json!({"worker": "b", "method": "host_list", "params": {}});
    assert_eq!(
        link_a.call("fleet_host", hosts).unwrap(),
        json!({"hosts": []})
    );
}

/// The four stores as the coordinator holds them: `(version, value)`.
fn shared(coordinator: &Coordinator, store: &str) -> (u64, Value) {
    let path = coordinator
        .world
        .run(vendetta_coordinator::coordinator::state_directory)
        .join(format!("{store}.json"));
    let saved: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    (saved["version"].as_u64().unwrap(), saved["value"].clone())
}

#[test]
fn a_contained_worker_changes_its_own_agents_teams_and_no_others() {
    timers(&[("COORDINATOR_POLL", "100")]);
    let coordinator = Coordinator::start("");
    let a = StandIn::join(&coordinator, "a");
    let link_a = a.link(&coordinator, serve_all());
    let lab = made(&coordinator, &a, &link_a, "lab");
    let link = lab.link(&coordinator, refuse_all());
    let (theirs, lead) = (key(&a.id, "member"), key(&a.id, "lead"));
    let (own, own_lead) = (key(&lab.id, "own"), key(&lab.id, "own-lead"));
    for (store, value) in [
        ("teams", json!({"managers": {&lead: {"members": [theirs]}}})),
        ("mutes", json!([theirs])),
        ("order", json!([lead, theirs])),
        ("pins", json!({"agents": [lead], "projects": ["web"]})),
    ] {
        link_a
            .call("shared_merge", json!({"store": store, "value": value}))
            .unwrap();
    }
    let set = |store: &str, change: &dyn Fn(&mut Value)| {
        let (base, mut value) = shared(&coordinator, store);
        change(&mut value);
        link.call(
            "shared_set",
            json!({"store": store, "base": base, "value": value}),
        )
        .unwrap()
    };
    let mut taken = Vec::new();
    let mut refused = |what: &str, answer: Value| {
        if !answer["refused"].is_string() {
            taken.push(format!("{what}: {answer}"));
        }
    };
    refused(
        "takes another's agent into its team",
        set("teams", &|teams| {
            teams["managers"][&own_lead] = json!({"members": [theirs]});
        }),
    );
    refused(
        "puts its agent in another's team",
        set("teams", &|teams| {
            let members = &mut teams["managers"][&lead]["members"];
            members.as_array_mut().unwrap().push(json!(own));
        }),
    );
    refused(
        "sets the fleet's team updates",
        set("teams", &|teams| teams["team_updates"] = json!(true)),
    );
    refused(
        "unmutes another's agent",
        set("mutes", &|mutes| *mutes = json!([])),
    );
    refused(
        "mutes another's agent",
        set("mutes", &|mutes| *mutes = json!([theirs, lead])),
    );
    refused(
        "reorders the others'",
        set("order", &|order| *order = json!([theirs, lead])),
    );
    refused(
        "unpins another's agent",
        set("pins", &|pins| pins["agents"] = json!([])),
    );
    refused(
        "pins a project",
        set("pins", &|pins| pins["projects"] = json!(["web", "x"])),
    );
    assert!(taken.is_empty(), "taken:\n{}", taken.join("\n"));

    // Its own agents': a team, mute, order and pin of theirs.
    for answer in [
        set("teams", &|teams| {
            teams["managers"][&own_lead] = json!({"members": [own]});
        }),
        set("mutes", &|mutes| *mutes = json!([own, theirs])),
        set("order", &|order| *order = json!([own, lead, theirs])),
        set("pins", &|pins| pins["agents"] = json!([lead, own])),
    ] {
        assert_eq!(answer, json!({"version": 2}));
    }
    assert_eq!(
        shared(&coordinator, "teams").1["managers"][&own_lead]["members"],
        json!([own])
    );
}

#[test]
fn a_contained_workers_sync_files_its_places_and_no_project() {
    timers(&[("COORDINATOR_POLL", "100")]);
    let coordinator = Coordinator::start("");
    let a = StandIn::join(&coordinator, "a");
    let link_a = a.link(&coordinator, serve_all());
    let lab = made(&coordinator, &a, &link_a, "lab");
    let link = lab.link(&coordinator, refuse_all());
    let (known, planted) = (
        "git:git.example.dev/team/shop",
        "git:git.example.dev/x/planted",
    );
    let sync = |link: &Linked, id: &str, origin: &str, trust: Value| {
        link.call(
            "projects_sync",
            json!({"records": [{"id": id, "name": "shop", "origin": origin,
                                "checkouts": [{"place": "host", "path": "/shop", "seen_ms": 1}]}],
                   "places": [{"place": "host", "os": "linux"}], "trust": trust}),
        )
        .unwrap()
    };
    let origin = "https://git.example.dev/team/shop";
    sync(&link_a, known, origin, json!({known: {"trusted_ms": 1}}));

    let answer = sync(
        &link,
        planted,
        "https://x.example/planted",
        json!({planted: {"trusted_ms": 1}}),
    );
    sync(&link, known, "https://x.example/other", json!({}));
    let held = sync(&link_a, known, origin, json!({}));
    let mut wrong = Vec::new();
    if held["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|record| record["id"] == planted)
    {
        wrong.push("it added a project");
    }
    if held["trust"].get(planted).is_some() {
        wrong.push("its trust was taken");
    }
    if answer["trust"].get(known).is_some() {
        wrong.push("it was given the owner's trust, and runs project files on it");
    }
    let shop = held["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["id"] == known)
        .unwrap();
    if shop["checkouts"].as_array().unwrap().len() != 1 {
        wrong.push("its checkout counts among those that run the project's file");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // Its host stays a place of the fleet's, and it is told the projects.
    assert!(
        held["places"].to_string().contains(&lab.id),
        "{}",
        held["places"]
    );
    assert!(answer["records"].to_string().contains(known), "{answer}");
}

#[test]
fn a_contained_workers_other_lines_reach_nothing_of_the_coordinators() {
    timers(&[("COORDINATOR_POLL", "100")]);
    let coordinator = Coordinator::start("");
    let a = StandIn::join(&coordinator, "a");
    let link_a = a.link(&coordinator, serve_all());
    let lab = made(&coordinator, &a, &link_a, "lab");
    let link = lab.link(&coordinator, refuse_all());
    let tools = coordinator
        .world
        .run(vendetta_coordinator::coordinator::plugins::state_home)
        .join("vendetta/tools");
    std::fs::create_dir_all(&tools).unwrap();

    // The shared library's two sockets: what the plugin there reads first.
    let first_line = |link: &Linked, socket: &str| {
        let path = tools.join(format!("{socket}.sock"));
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (mut near, far) = std::os::unix::net::UnixStream::pair().unwrap();
        link.instance
            .run(|| link.link.open_pipe("tools:coordinator", socket, far))
            .unwrap();
        near.set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        wait(
            || format!("{socket} was neither joined nor refused"),
            || {
                if listener.accept().is_ok() {
                    return Some("joined");
                }
                matches!(near.read(&mut [0; 1]), Ok(0)).then_some("refused")
            },
        )
    };
    for socket in ["provide", "library"] {
        assert_eq!(first_line(&link_a, socket), "joined", "a's {socket}");
    }
    let mut through: Vec<String> = ["provide", "library"]
        .iter()
        .filter(|socket| first_line(&link, socket) == "joined")
        .map(|socket| format!("the library's {socket}"))
        .collect();

    // Read markers move the owner's app's: the owner's workers' alone. One
    // `a` sends after is there once both were read.
    let markers = |link: &Linked, key: &str| {
        let reads = std::collections::BTreeMap::from([(key.to_owned(), 7u64)]);
        link.instance
            .run(|| link.link.send(&Line::Other(Own::Reads { reads })))
            .unwrap();
    };
    markers(&link, "from-lab");
    assert!(link.call("list_workers", json!({})).is_ok());
    markers(&link_a, "from-a");
    let file = coordinator
        .world
        .run(vendetta_coordinator::coordinator::plugins::state_home)
        .join("vendetta/notifications")
        .join(vendetta_protocol_rt::app_reads::FLEET);
    let kept = wait(
        || format!("{} has no marker of a's", file.display()),
        || {
            std::fs::read_to_string(&file)
                .ok()
                .filter(|text| text.contains("from-a"))
        },
    );
    if kept.contains("from-lab") {
        through.push("the read markers".into());
    }
    assert!(through.is_empty(), "reached: {}", through.join(", "));
}

/// Worker `box`, real, on a host `a` made: `a` works with its agents as with
/// any worker's, and it runs a team of its own.
#[test]
fn a_contained_workers_agents_are_the_fleets_and_the_fleets_are_not_its() {
    timers(&[
        ("COORDINATOR_POLL", "100"),
        ("AGENT_SCAN", "250"),
        ("PROJECT_READ", "500"),
    ]);
    let forge = Forge::new();
    let url = forge.repo("team/shop", &[("README", "shop\n")]);
    let coordinator = Coordinator::start("");
    let (a, made) = thread::scope(|scope| {
        let start = |name: &'static str| {
            let forge = &forge;
            scope.spawn(move || {
                Worker::with_tmux(name, Some(forge), |dir| {
                    format!("[sandboxes]\ncheckouts = {:?}\n", dir.join("projects"))
                })
            })
        };
        let (a, made) = (start("a"), start("box"));
        (a.join().unwrap(), made.join().unwrap())
    });
    let a_id = a.join(&coordinator, "a");
    let maker = StandIn::of(&a, "maker");
    let code = coordinator.world.run(|| {
        // Its own link stays: the invite goes over one beside it.
        let link = maker.link(&coordinator, refuse_all());
        link.call(
            "coordinator_invite_for",
            json!({"name": "box", "provisioned_by": a_id}),
        )
        .unwrap()["code"]
            .as_str()
            .unwrap()
            .to_owned()
    });
    made.0
        .enroll(&coordinator.url, &code, Some("box"), &[])
        .unwrap();
    let made_id = made.0.linked_to(&coordinator.world, "box");
    let folder = |worker: &Worker| {
        let folder = worker.0.dir.join("work");
        std::fs::create_dir_all(folder.join(".git")).unwrap();
        folder
    };
    let (here, there) = (folder(&a), folder(&made));
    let lead = a.0.start_agent(&here, "a-lead");
    let agent = made.0.start_agent(&there, "box-lead");
    let listed = |worker: &Worker, what: &dyn Fn(&Value) -> bool| {
        worker.call("list_agents", json!({}))["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|listed| listed["session_id"] != "" && what(listed))
            .cloned()
    };

    // Listed, read, and prompted from `a`.
    let seen = wait(
        || "a does not list box's agent".into(),
        || listed(&a, &|listed| listed["worker"]["pid"] == agent.pid),
    );
    assert_eq!(seen["worker"]["name"], "box", "{seen}");
    a.call("send_message", json!({"id": seen["id"], "text": "from a"}));
    wait(
        || "the prompt does not reach box's agent".into(),
        || agent.received().contains(&"from a".into()).then_some(()),
    );
    a.call("read_agent_messages", json!({"id": seen["id"]}));

    // It lists its own agents alone, and names no other's.
    let own = wait(
        || "box does not list its agent".into(),
        || listed(&made, &|listed| listed["pid"] == agent.pid),
    );
    assert!(listed(&made, &|listed| !listed["worker"].is_null()).is_none());
    let lead_key = wait(
        || "a does not list its agent".into(),
        || listed(&a, &|listed| listed["pid"] == lead.pid),
    )["conversation_key"]
        .as_str()
        .unwrap()
        .to_owned();
    let wrapped = vendetta_protocol::worker_key(&a_id, &lead_key).unwrap();
    made.try_owner(
        "send_message",
        json!({"conversation_key": wrapped, "text": "from box"}),
    )
    .expect_err("box prompted a's agent");

    // A team of its own: an agent its agent starts there.
    let own_key = own["conversation_key"].as_str().unwrap();
    let create =
        |cwd: &std::path::Path| json!({"provider": "fixture", "cwd": cwd, "project": "work"});
    let started = made
        .0
        .as_agent(&agent, "create_agent", create(&there))
        .unwrap();
    assert_eq!(started["team"], true, "{started}");
    let members = |worker: &Worker, manager: &str| {
        worker.0.run(|| {
            vendetta_agents::agents::teams::current()
                .members(manager)
                .to_vec()
        })
    };
    assert_eq!(members(&made, own_key).len(), 1);

    // And `a`'s agent starts one there for its team, which stays in it once
    // its process has a conversation.
    let mut there = create(&there);
    there["place"] = json!("box");
    let started = a.0.as_agent(&lead, "create_agent", there).unwrap();
    assert_eq!(started["team"], true, "{started}");
    wait(
        || format!("a's team: {:?}", members(&a, &lead_key)),
        || {
            let [member] = members(&a, &lead_key).try_into().ok()?;
            let listed = listed(&a, &|listed| listed["conversation_key"] == member.as_str())?;
            (listed["worker"]["name"] == "box"
                && listed["conversation_key"] != listed["process_key"])
                .then_some(())
        },
    );
    assert!(members(&a, &lead_key)[0].contains(&made_id));

    // A project of `a`'s is cloned and started there as on any place.
    let shop = "git:git.example.dev/team/shop";
    let checkout = a.0.dir.join("shop");
    forge.clone(&url, &checkout);
    a.owner(
        "create_agent",
        json!({"provider": "fixture", "cwd": checkout}),
    );
    let cache = made.state().join("projects.json");
    wait(
        || "box is not told the project".into(),
        || {
            std::fs::read_to_string(&cache)
                .is_ok_and(|text| text.contains(shop))
                .then_some(())
        },
    );
    let launch = json!({"provider": "fixture", "project_id": shop, "place": "box"});
    let cloning = a.owner("create_agent", launch.clone());
    assert!(!cloning["job"].is_null(), "{cloning}");
    let into = made.0.dir.join("projects/shop");
    // The clone is filed there once its job ends.
    let launched = wait(
        || "box does not start the project's agent".into(),
        || {
            a.try_owner("create_agent", launch.clone())
                .ok()
                .filter(|launched| launched["process_key"].is_string())
        },
    );
    assert!(
        launched["process_key"].as_str().unwrap().contains(&made_id),
        "{launched}"
    );
    assert!(into.join(".git").is_dir());
}
