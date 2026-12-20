//! Manager updates for a sandbox's own manager:
//!
//! - the owner sets its own setting through the host, by either of its keys,
//!   and only the owner does;
//! - the host's global setting reaches the sandbox, and a sandbox that
//!   strays from it is brought back;
//! - its quiet reply to a team update stays silent on the host, and a loud
//!   one alerts.

use super::sandbox::Host;
use super::wait;
use serde_json::{Value, json};

const NAME: &str = "demo";

const NOTICE: &str = "Vendetta team update";

struct Pair {
    host: Host,
    manager: Value,
    member: Value,
    manager_pid: u32,
    /// The sandbox's fixture agents, held: one ends when dropped.
    manager_agent: super::Agent,
    member_agent: super::Agent,
}

/// A sandbox with a manager and its muted member, both idle.
fn pair() -> Pair {
    let host = Host::start_with(
        "host",
        &[NAME],
        "",
        &[
            ("VENDETTA_TEST_LINK_REFRESH_MS", "300"),
            ("VENDETTA_TEST_RELAY_WINDOW_MS", "400"),
        ],
    );
    host.create(NAME);
    let repo = &host.repos[NAME];
    for _ in 0..2 {
        host.worker
            .call(
                "create_agent",
                json!({"project": NAME, "provider": "fixture", "cwd": repo}),
            )
            .unwrap();
    }
    let mut agents = Vec::new();
    wait("two sandbox agents idle", || {
        agents = host
            .agents(NAME)
            .into_iter()
            .filter(|agent| agent["state"] == "idle" && agent["session_id"] != "")
            .collect();
        agents.len() == 2
    });
    let owner = host.worker.owner();
    let as_owner = |method: &str, params: Value| host.worker.as_agent(&owner, method, params);
    let (manager, member) = (agents[0].clone(), agents[1].clone());
    as_owner(
        "assign_agents",
        json!({"manager": manager["conversation_key"], "members": [member["conversation_key"]]}),
    )
    .unwrap();
    as_owner(
        "mute_agents",
        json!({"agents": [member["conversation_key"]], "muted": true}),
    )
    .unwrap();
    let pid = |agent: &Value| agent["sandbox"]["pid"].as_u64().unwrap() as u32;
    let inside = host.inside(NAME);
    Pair {
        manager_agent: inside.agent_at(pid(&manager)),
        member_agent: inside.agent_at(pid(&member)),
        manager_pid: pid(&manager),
        manager: manager["conversation_key"].clone(),
        member: member["conversation_key"].clone(),
        host,
    }
}

impl Pair {
    fn as_owner(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let owner = self.host.worker.owner();
        self.host.worker.as_agent(&owner, method, params)
    }

    /// The manager's `team_updates` as the host's `teams` lists it.
    fn shown(&self) -> Value {
        let teams = self.host.worker.call("teams", json!({})).unwrap();
        teams["teams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|team| team["manager"] == self.manager)
            .map_or(Value::Null, |team| team["team_updates"].clone())
    }

    fn inside_global(&self) -> Value {
        self.host.inside(NAME).call("teams", json!({})).unwrap()["team_updates"].clone()
    }

    /// What the sandbox's agent `pid` was typed.
    fn typed(&self, pid: u32) -> String {
        std::fs::read_to_string(
            self.host
                .home(NAME)
                .join(format!(".local/state/world/input-{pid}.log")),
        )
        .unwrap_or_default()
    }

    /// A turn of `agent`, a sandbox's fixture agent held by this pair.
    fn turn(&self, agent: &super::Agent, text: &str) {
        let inside = self.host.inside(NAME);
        inside.status(agent, json!({"state": "running", "detail": "Working"}));
        wait("the agent runs", || {
            inside.call("list_agents", json!({})).is_ok_and(|listing| {
                listing["agents"].as_array().is_some_and(|agents| {
                    agents
                        .iter()
                        .any(|listed| listed["pid"] == agent.pid && listed["state"] == "running")
                })
            })
        });
        inside.seen_running(agent);
        super::worker::Worker::reply_in(
            &self
                .host
                .home(NAME)
                .join(".local/state/world/fixture-home/sessions/fixture"),
            agent,
            text,
        );
        inside.status(agent, json!({"state": "idle", "detail": "Done"}));
        // Its notifications heard the turn end before another begins.
        inside.seen_ended(agent);
    }
}

#[test]
fn a_sandbox_managers_setting_is_set_through_the_host_by_either_key_and_only_by_the_owner() {
    let pair = pair();
    wait("the sandbox's team listed", || pair.shown() == json!(false));

    // The manager's own setting is the sandbox's, set through the host.
    let set = pair
        .as_owner(
            "set_team_updates",
            json!({"agent": pair.manager, "on": true}),
        )
        .unwrap();
    assert_eq!(set, json!({"agent": pair.manager, "on": true}));
    wait("the override listed", || pair.shown() == json!(true));
    assert_eq!(pair.inside_global(), json!(false));

    // Named by its process key, the answer names its conversation, wrapped.
    let process = pair
        .host
        .agents(NAME)
        .into_iter()
        .find(|agent| agent["conversation_key"] == pair.manager)
        .unwrap()["process_key"]
        .clone();
    let set = pair
        .as_owner("set_team_updates", json!({"agent": process, "on": false}))
        .unwrap();
    assert_eq!(set, json!({"agent": pair.manager, "on": false}));
    wait("the override gone", || pair.shown() == json!(false));

    // A member leads no team, as on the host.
    let refused = pair.as_owner(
        "set_team_updates",
        json!({"agent": pair.member, "on": true}),
    );
    assert!(format!("{:#}", refused.unwrap_err()).contains("manages no team"));

    // An agent, the host's own or a sandbox's, never sets it.
    let host_agent = pair
        .host
        .worker
        .start_agent(&pair.host.repos[NAME], "host-agent");
    for params in [
        json!({"agent": pair.manager, "on": true}),
        json!({"on": true}),
    ] {
        let refused = pair
            .host
            .worker
            .as_agent(&host_agent, "set_team_updates", params);
        assert!(
            format!("{:#}", refused.unwrap_err()).contains("owner_only"),
            "an agent set Manager updates"
        );
    }
    assert_eq!(pair.shown(), json!(false));
}

#[test]
fn a_sandbox_follows_the_hosts_global_setting_and_a_sandbox_that_strays_returns() {
    let pair = pair();
    wait("the sandbox's team listed", || pair.shown() == json!(false));

    // The host commits its own, then each sandbox follows on its own refresh.
    let set = pair
        .as_owner("set_team_updates", json!({"on": true}))
        .unwrap();
    assert_eq!(set, json!({"on": true}));
    wait("the sandbox follows the global setting", || {
        pair.inside_global() == json!(true) && pair.shown() == json!(true)
    });

    // One set inside to differ is brought back to the host's.
    let inside = pair.host.inside(NAME);
    inside
        .as_agent(&inside.owner(), "set_team_updates", json!({"on": false}))
        .unwrap();
    wait("the sandbox is brought back", || {
        pair.inside_global() == json!(true)
    });

    // A manager's override is computed against the host's global setting.
    pair.as_owner(
        "set_team_updates",
        json!({"agent": pair.manager, "on": false}),
    )
    .unwrap();
    wait("the override listed", || pair.shown() == json!(false));
    assert_eq!(pair.inside_global(), json!(true));

    // A refused call changes nothing in a sandbox.
    let refused = pair.as_owner("set_team_updates", json!({"on": "yes"}));
    assert!(refused.is_err());
    assert_eq!(pair.inside_global(), json!(true));
    assert_eq!(pair.shown(), json!(false));
}

#[test]
fn a_sandbox_managers_turn_for_a_team_update_is_quiet_unless_its_setting_is_on() {
    let pair = pair();
    wait("the sandbox's team listed", || pair.shown() == json!(false));
    let quiet = || {
        pair.host
            .agents(NAME)
            .into_iter()
            .find(|agent| agent["conversation_key"] == pair.manager)
            .map(|agent| agent["quiet"].clone())
    };
    let told = |from: usize| {
        pair.typed(pair.manager_pid)
            .get(from..)
            .is_some_and(|text| text.contains(NOTICE))
    };

    // Off: the sandbox's relay sends the update quietly, and the host lists
    // the manager's turn so.
    let before = pair.typed(pair.manager_pid).len();
    pair.turn(&pair.member_agent, "MEMBER_ONE");
    wait("the manager told", || told(before));
    wait("its turn is quiet", || quiet() == Some(json!(true)));
    pair.turn(&pair.manager_agent, "MANAGER_ONE");

    // On, for this manager: the turn an update starts alerts as any does.
    pair.as_owner(
        "set_team_updates",
        json!({"agent": pair.manager, "on": true}),
    )
    .unwrap();
    let before = pair.typed(pair.manager_pid).len();
    pair.turn(&pair.member_agent, "MEMBER_TWO");
    wait("the manager told again", || told(before));
    wait("its turn is no quiet one", || quiet() == Some(json!(false)));
}
