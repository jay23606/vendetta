//! Replays `fixtures/kit/people.json`: shared chats, token counts, and times
//! as the iOS kit worded them, and `fixtures/kit/sharing.json`: who a chat is
//! shared with.
mod common;

use serde_json::{Value, json};
use vendetta_kit::{names, sharing, words};

fn fixture() -> Value {
    common::kit("people")
}

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .map(|list| list.iter().map(|v| v.as_str().unwrap_or("")).collect())
        .unwrap_or_default()
}

#[test]
fn shared_chats_read_as_on_ios() {
    for case in fixture()["shared"].as_array().unwrap() {
        let linked = case["linked"].as_bool().unwrap();
        assert_eq!(sharing::shared_label("Georgi"), case["label"]);
        assert_eq!(
            json!(sharing::shared_state_note("Georgi", linked)),
            case["note"]
        );
        assert_eq!(
            sharing::shared_accessibility("Georgi", linked),
            case["a11y"]
        );
        assert_eq!(
            json!(sharing::composer_note("Georgi", linked)),
            case["composer"]
        );
        assert_eq!(json!(sharing::allows(Some(linked), "send")), case["drives"]);
        assert_eq!(
            json!(sharing::allows(Some(linked), "stop")),
            case["manages"]
        );
        let peer = if linked { "linked" } else { "unreachable" };
        assert_eq!(sharing::peer_state_label(peer), case["peer"]);
    }
    for case in common::kit("sharing")["shared"].as_array().unwrap() {
        assert_eq!(
            names::shared_with(&strs(&case["names"])).as_deref(),
            case["label"].as_str(),
            "{case}"
        );
    }
}

#[test]
fn token_counts_and_times_read_as_on_ios() {
    let fixture = fixture();
    let now = 1_700_000_000_000;
    for case in fixture["tokens"].as_array().unwrap() {
        assert_eq!(
            words::tokens(case["count"].as_i64().unwrap()),
            case["text"],
            "{case}"
        );
    }
    for case in fixture["times"].as_array().unwrap() {
        let delta = case["delta"].as_i64().unwrap();
        assert_eq!(
            words::countdown(now + delta, now),
            case["countdown"],
            "{case}"
        );
        assert_eq!(words::ago(now - delta, now), case["ago"], "{case}");
        assert_eq!(
            words::deletes_in(now + delta, now),
            case["deletes"],
            "{case}"
        );
    }
}
