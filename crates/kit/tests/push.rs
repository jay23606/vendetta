//! Replays `fixtures/kit/push.json`: the chat a tapped push opens, and the
//! shown notices a read or an answer closes.
mod common;

use vendetta_kit::push;

#[test]
fn a_push_opens_its_chat_by_fleet_key_first() {
    let cases = common::kit("push");
    let topics: Vec<(String, Option<String>)> =
        serde_json::from_value(cases["topics"].clone()).unwrap();
    let listed = topics.iter().map(|(id, key)| (id.as_str(), key.as_deref()));
    for case in cases["open"].as_array().unwrap() {
        let open = push::resolve(
            case["topic"].as_str(),
            case["fleetKey"].as_str(),
            listed.clone(),
        );
        assert_eq!(serde_json::to_value(open).unwrap(), case["open"], "{case}");
    }
}

#[test]
fn reads_and_answers_close_their_notices() {
    let cases = common::kit("push");
    for case in cases["cleared"].as_array().unwrap() {
        let (notice, clear) = (&case["notice"], &case["clear"]);
        let got = push::cleared(
            notice[0].as_str(),
            notice[1].as_str(),
            clear[0].as_str(),
            clear[1].as_str(),
            clear[2].as_str(),
        );
        assert_eq!(got, case["cleared"].as_bool().unwrap(), "{case}");
    }
}
