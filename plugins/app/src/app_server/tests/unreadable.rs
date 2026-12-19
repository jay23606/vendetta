//! A router whose saved state can't be read tells the owner: the app keeps
//! serving the chats it last had, so nothing else would show they stopped.

use super::plugin::{Plugin, Reply, Worker, state, wait_for};
use super::sandbox::Sandbox;
use super::*;

#[test]
fn a_state_that_cannot_be_read_alerts_the_owner() {
    let (directory, state) = state();
    std::fs::write(state.join("messaging-app-native-owner.json"), b"{not json").unwrap();
    let sandbox = Sandbox::default();
    let worker = Worker::serve(
        state.join("control.sock"),
        move |method, params| match method {
            "alert" => Reply::Ok(
                json!({"id": 1, "at_ms": 0, "conversation_key": null, "origin": "plugin"}),
            ),
            _ => sandbox.answer(method, params),
        },
    );
    let _plugin = Plugin::start(directory, None, None);
    let alerts = wait_for("the owner's alert", || {
        let alerts = worker.called("alert");
        (!alerts.is_empty()).then_some(alerts)
    });
    let text = alerts[0]["text"].as_str().unwrap();
    assert!(text.starts_with("app messaging stopped"), "{text}");
    assert!(text.chars().count() <= 300);
}
