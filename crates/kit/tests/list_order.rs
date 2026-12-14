//! The owner's pins as the engine keeps them. The order itself is the
//! server's: `vendetta-list-order`.
use serde_json::json;
use vendetta_kit::chat::{Chat, Pinned};

#[test]
fn the_engine_keeps_the_owners_pins_from_the_snapshot_and_the_event() {
    let mut chat = Chat::default();
    chat.apply(
        &json!({"type": "snapshot", "epoch": "e1", "seq": 1, "device": "d1",
        "features": {}, "topics": [], "groups": [], "messages": [],
        "pinned": {"agents": ["a", "b"], "projects": ["alpha"]}}),
    );
    assert!(chat.take_changes().pinned);
    assert_eq!(
        chat.state.pinned,
        Pinned {
            agents: vec!["a".into(), "b".into()],
            projects: vec!["alpha".into()],
        }
    );
    chat.apply(&json!({"type": "pinned", "seq": 2, "agents": ["b"], "projects": []}));
    assert!(chat.take_changes().pinned);
    assert_eq!(chat.state.pinned.agents, ["b"]);
    assert!(chat.state.pinned.projects.is_empty());
    // A snapshot without pins holds none.
    chat.apply(
        &json!({"type": "snapshot", "epoch": "e1", "seq": 3, "device": "d1",
        "features": {}, "topics": [], "groups": [], "messages": []}),
    );
    assert_eq!(chat.state.pinned, Pinned::default());
    // Saved and loaded with the rest.
    chat.apply(&json!({"type": "pinned", "seq": 4, "agents": ["c"], "projects": ["beta"]}));
    let mut loaded = Chat::default();
    assert!(loaded.load_meta(&chat.save_meta()));
    assert_eq!(loaded.state.pinned, chat.state.pinned);
}
