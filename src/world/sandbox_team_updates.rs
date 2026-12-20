//! Manager updates for a sandbox's own manager: the owner sets its own
//! setting through the host, and the host's global one reaches the sandbox.

use super::sandbox::Host;
use super::wait;
use serde_json::{Value, json};

const NAME: &str = "demo";

#[test]
fn a_sandbox_managers_updates_follow_the_hosts_global_setting_and_its_own_override() {
    let host = Host::start_with(
        "host",
        &[NAME],
        "",
        &[("VENDETTA_TEST_LINK_REFRESH_MS", "300")],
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
    let mut keys = Vec::new();
    wait("two sandbox agents idle", || {
        keys = host
            .agents(NAME)
            .into_iter()
            .filter(|agent| agent["state"] == "idle" && agent["session_id"] != "")
            .map(|agent| agent["conversation_key"].clone())
            .collect();
        keys.len() == 2
    });
    let owner = host.worker.owner();
    let as_owner = |method: &str, params: Value| host.worker.as_agent(&owner, method, params);
    let (manager, member) = (keys[0].clone(), keys[1].clone());
    as_owner(
        "assign_agents",
        json!({"manager": manager, "members": [member]}),
    )
    .unwrap();
    let shown = |host: &Host| -> Value {
        let teams = host.worker.call("teams", json!({})).unwrap();
        teams["teams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|team| team["manager"] == manager)
            .map_or(Value::Null, |team| team["team_updates"].clone())
    };
    wait("the sandbox's team listed", || shown(&host) == json!(false));

    // The host's global setting reaches the sandbox, with no manager named.
    as_owner("set_team_updates", json!({"on": true})).unwrap();
    wait("the sandbox follows the global setting", || {
        shown(&host) == json!(true)
            && host.inside(NAME).call("teams", json!({})).unwrap()["team_updates"] == true
    });

    // The manager's own setting is the sandbox's, set through the host.
    let set = as_owner("set_team_updates", json!({"agent": manager, "on": false})).unwrap();
    assert_eq!(set, json!({"agent": manager, "on": false}));
    wait("the override listed", || shown(&host) == json!(false));
    let inside = host.inside(NAME).call("teams", json!({})).unwrap();
    assert_eq!(inside["team_updates"], true, "{inside}");

    // An agent leading no team is refused, as on the host.
    let refused = as_owner("set_team_updates", json!({"agent": member, "on": true}));
    assert!(
        format!("{:#}", refused.unwrap_err()).contains("manages no team"),
        "a member"
    );
}
