//! A manager shared with this person keeps its sharer's Manager updates
//! setting: `set_team_updates` naming one is refused, as the other team
//! calls are, and the owner's global setting still sets.

use super::*;

#[test]
fn a_shared_managers_updates_setting_is_its_sharers_and_refused_here() {
    let (dir, instance) = super::worker::folders("admin");
    let state = instance.run(vendetta_protocol_rt::state_directory);
    super::people::registry(&state, &[("ana", "Ana")]);
    let path = dir.path().to_path_buf();
    let worker = super::worker::Worker::start_in(
        instance,
        &path,
        Some(dir),
        "[people]\nmaster = false\n",
        None,
    )
    .unwrap();
    let owner = worker.owner();
    let inner = vendetta_protocol::serialized_key("conversation", &["claude", "m"]);
    let shared = vendetta_protocol::peer_key("ana", &inner).unwrap();
    for method in ["set_team_updates", "team"] {
        let params = if method == "team" {
            json!({"manager": shared})
        } else {
            json!({"agent": shared, "on": true})
        };
        let refused = worker.as_agent(&owner, method, params).unwrap_err();
        assert!(
            format!("{refused:#}").contains("peer_unsupported"),
            "{method}: {refused:#}"
        );
    }
    // The owner's own global setting is no shared agent's.
    let set = worker
        .as_agent(&owner, "set_team_updates", json!({"on": true}))
        .unwrap();
    assert_eq!(set, json!({"on": true}));
    assert_eq!(
        worker.call("teams", json!({})).unwrap()["team_updates"],
        true
    );
}
