//! An agent asks the owner to run an owner-only method (`secret_run`): a card
//! in its chat shows the method and its arguments, the method runs once, as
//! the owner, only when they allow it, and its answer goes back to the agent.
//! Approvals are never run this way.

use super::*;

fn refused(result: anyhow::Result<Value>) -> String {
    let error = format!("{:#}", result.expect_err("refused"));
    assert!(error.contains("owner_only"), "{error}");
    error
}

fn workflow(world: &World, name: &str) -> PathBuf {
    let folder = world.dir.path().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("vendetta-workflow.toml"),
        format!(
            "vendetta_workflow = 1\nname = \"{name}\"\nversion = \"1\"\n\
             description = \"Careful agents.\"\n[instructions]\nagent = \"agent.md\"\n"
        ),
    )
    .unwrap();
    std::fs::write(folder.join("agent.md"), "Check twice.\n").unwrap();
    folder
}

#[test]
fn an_owner_only_method_runs_for_an_agent_once_the_owner_allows_it_on_its_card() {
    let world = World::new();
    let agent = world.spawn(&world.project("run-project"), "run-agent");
    let key = agent.key();
    let careful = workflow(&world, "careful");
    let other = workflow(&world, "other");
    let install = |source: &Path| json!({"source": source, "live": true, "projects": []});
    let installed = || -> Vec<String> {
        world.call("workflows", json!({})).unwrap()["workflows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let ask = |source: &Path, request: Option<&Value>| {
        let mut args = json!({
            "method": "workflow_install", "params": install(source), "wait_ms": 0,
        });
        if let Some(request) = request {
            args["request"] = request.clone();
        }
        world.secret(Some(&agent), "secret_run", args)
    };

    // The agent alone cannot; asking raises one card and runs nothing.
    refused(world.call_as(&agent, "workflow_install", install(&careful)));
    let asked = ask(&careful, None).unwrap();
    assert_eq!(asked["state"], "pending", "{asked}");
    assert_eq!(asked["request"], ask(&careful, None).unwrap()["request"]);
    assert!(!installed().contains(&"careful".to_owned()));
    let requests = world.secret(None, "secret_requests", json!({})).unwrap();
    let cards: Vec<&Value> = requests["requests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|card| card["confirm"]["subject"] == "command")
        .collect();
    assert_eq!(cards.len(), 1, "{requests}");
    let card = cards[0];
    assert_eq!(card["id"], asked["request"]);
    assert_eq!(card["requester"]["conversation_key"], key.as_str());
    let titles: Vec<&str> = card["confirm"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Method", "live", "projects", "source"], "{card}");
    assert_eq!(card["confirm"]["changes"][0]["detail"], "workflow_install");

    // It cannot decide its own card, nor pick the answer up for another command.
    let decide = json!({"request": card["id"], "allow": true});
    refused(world.secret(Some(&agent), "secret_decide", decide.clone()));
    let error = ask(&other, Some(&asked["request"])).unwrap_err();
    assert!(
        format!("{error:#}").contains("no such request"),
        "{error:#}"
    );
    assert_eq!(
        ask(&careful, Some(&asked["request"])).unwrap()["state"],
        "pending"
    );
    assert!(!installed().contains(&"careful".to_owned()));

    // The owner allows it: the method runs once, and its answer goes to the agent.
    world.secret(None, "secret_decide", decide).unwrap();
    let ran = ask(&careful, Some(&asked["request"])).unwrap();
    assert_eq!(ran["state"], "granted", "{ran}");
    assert_eq!(ran["result"]["name"], "careful", "{ran}");
    assert!(installed().contains(&"careful".to_owned()));
    let error = ask(&careful, Some(&asked["request"])).unwrap_err();
    assert!(format!("{error:#}").contains("used already"), "{error:#}");

    // The owner declines another: nothing runs, and the agent is told.
    let declined = ask(&other, None).unwrap();
    assert_eq!(declined["state"], "pending");
    world
        .secret(
            None,
            "secret_decide",
            json!({"request": declined["request"], "allow": false}),
        )
        .unwrap();
    let answer = ask(&other, Some(&declined["request"])).unwrap();
    assert_eq!(answer["state"], "denied", "{answer}");
    assert!(answer.get("result").is_none());
    assert!(!installed().contains(&"other".to_owned()));
}

#[test]
fn approvals_are_never_asked_and_only_agents_ask() {
    let world = World::new();
    let agent = world.spawn(&world.project("never-project"), "never-agent");
    for method in [
        "answer_agent_dialog",
        "answer_agent_approval",
        "answer_agent_question",
        "owner_agents_confirm",
        "credential_approve",
        "secret_decide",
        "secret_policy_confirm",
        "secret_run",
    ] {
        let error = refused(world.secret(
            Some(&agent),
            "secret_run",
            json!({"method": method, "params": {}, "wait_ms": 0}),
        ));
        assert!(
            error.contains("never run on an agent's ask"),
            "{method}: {error}"
        );
    }
    let error = world
        .secret(
            Some(&agent),
            "secret_run",
            json!({"method": "no_such_method", "wait_ms": 0}),
        )
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("not a method an agent can ask"),
        "{error:#}"
    );
    let none = world.secret(None, "secret_requests", json!({})).unwrap();
    assert!(none["requests"].as_array().unwrap().is_empty(), "{none}");
    refused(world.secret(None, "secret_run", json!({"method": "workflows"})));
}

fn fleet(
    id: u64,
    commit: &str,
    confirmed: bool,
) -> vendetta_protocol::rpc::coordinator::FleetInstall {
    use vendetta_protocol::rpc::coordinator::{FleetInstall, FleetInstallWorker, InstallState};
    FleetInstall {
        id,
        plugin: "notes".into(),
        source: "me/notes".into(),
        commit: commit.into(),
        asks: vec!["Runs `./notes` as you".into()],
        confirmed,
        retry: 0,
        workers: vec![FleetInstallWorker {
            id: "a".into(),
            name: "arch".into(),
            state: InstallState::NeedsConfirm,
        }],
    }
}

fn cards(world: &World) -> Vec<Value> {
    world.secret(None, "secret_requests", json!({})).unwrap()["requests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|card| card["confirm"]["subject"] == "command")
        .cloned()
        .collect()
}

#[test]
fn an_agents_fleet_confirm_raises_a_card_with_what_installs_and_reports_how_the_run_ended() {
    let world = World::new();
    let agent = world.spawn(&world.project("fleet-project"), "fleet-agent");
    let ask = |request: Option<&Value>| {
        let mut args = json!({
            "method": "plugin_install_confirm", "params": {"id": 4}, "wait_ms": 0,
        });
        if let Some(request) = request {
            args["request"] = request.clone();
        }
        world.secret(Some(&agent), "secret_run", args)
    };
    // An entry with no commit read, one confirmed already, or none: no card.
    for entries in [
        vec![fleet(4, "", false)],
        vec![fleet(4, "0123456789abcdef", true)],
        vec![],
    ] {
        world.installs.borrow_mut().entries = entries;
        assert!(ask(None).is_err());
        assert!(cards(&world).is_empty());
    }
    world.installs.borrow_mut().entries = vec![fleet(4, "0123456789abcdef", false)];
    let asked = ask(None).unwrap();
    assert_eq!(asked["state"], "pending", "{asked}");
    let requests = cards(&world);
    assert_eq!(requests.len(), 1);
    let titles: Vec<&str> = requests[0]["confirm"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Plugin", "From", "Commit", "It asks for", "arch"]);
    assert_eq!(
        requests[0]["confirm"]["title"],
        "installing notes on every worker that turns it on"
    );

    // A worker's state moving does not end the card; the owner allows it, and the
    // run (which has no coordinator here) fails for the agent, who is told in its chat.
    world.installs.borrow_mut().entries[0].workers[0].state =
        vendetta_protocol::rpc::coordinator::InstallState::Installing;
    world
        .secret(
            None,
            "secret_decide",
            json!({"request": asked["request"], "allow": true}),
        )
        .unwrap();
    let error = ask(Some(&asked["request"])).unwrap_err();
    assert!(format!("{error:#}").contains("coordinator"), "{error:#}");
    let notes = serde_json::to_value(vendetta_agents::agents::annotations::notes()).unwrap();
    assert!(
        notes["notes"].as_array().unwrap().iter().any(|note| {
            note["conversation_key"] == agent.key().as_str()
                && note["text"].as_str().is_some_and(|text| {
                    text.contains("plugin_install_confirm failed") && !text.contains("Ran ")
                })
        }),
        "{notes}"
    );
    let error = ask(Some(&asked["request"])).unwrap_err();
    assert!(format!("{error:#}").contains("used already"), "{error:#}");
}

#[test]
fn what_cannot_run_is_refused_before_any_card_and_another_agent_cannot_pick_one_up() {
    let world = World::new();
    let agent = world.spawn(&world.project("first-project"), "first-agent");
    let second = world.spawn(&world.project("second-project"), "second-agent");
    for method in [
        "service_call",
        "plugin_call",
        "send_image",
        "read_agent",
        "send_message",
        "credential_sync",
        "sharing_set",
        "sharing_search",
        "master_feed",
        "deletions_list",
    ] {
        let error = world
            .secret(
                Some(&agent),
                "secret_run",
                json!({"method": method, "params": {}, "wait_ms": 0}),
            )
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("method an agent can ask")
                || format!("{error:#}").contains("handle")
                || format!("{error:#}").contains("never run")
                || format!("{error:#}").contains("only the caller it serves"),
            "{method}: {error:#}"
        );
    }
    let error = world
        .secret(
            Some(&agent),
            "secret_run",
            json!({"method": "workflow_install", "params": {"nope": 1}, "wait_ms": 0}),
        )
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("does not take these arguments"),
        "{error:#}"
    );
    assert!(cards(&world).is_empty());

    let asked = world
        .secret(
            Some(&agent),
            "secret_run",
            json!({"method": "workflows", "wait_ms": 0}),
        )
        .unwrap();
    let request = asked["request"].clone();
    world
        .secret(
            None,
            "secret_decide",
            json!({"request": request, "allow": true}),
        )
        .unwrap();
    let error = world
        .secret(
            Some(&second),
            "secret_run",
            json!({"method": "workflows", "wait_ms": 0, "request": request}),
        )
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("no such request"),
        "{error:#}"
    );
    let own = world
        .secret(
            Some(&agent),
            "secret_run",
            json!({"method": "workflows", "wait_ms": 0, "request": request}),
        )
        .unwrap();
    assert_eq!(own["state"], "granted", "{own}");
}
