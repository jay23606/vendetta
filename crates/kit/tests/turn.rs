//! Replays `fixtures/kit/turn.json`: when a chat's running turn began, over
//! every message the engine holds, and the call its working line shows.
mod common;

use serde_json::{Value, json};
use vendetta_kit::chat::Chat;
use vendetta_kit::models::{self, AgentState, ToolCall};

fn tools(value: &Value) -> Vec<ToolCall> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|t| ToolCall {
            name: t["name"].as_str().unwrap().to_owned(),
            detail: t["detail"].as_str().map(str::to_owned),
            done: t["done"].as_bool().unwrap_or(false),
        })
        .collect()
}

fn tool(call: &ToolCall) -> Value {
    let mut out = json!({ "name": call.name });
    if let Some(detail) = &call.detail {
        out["detail"] = json!(detail);
    }
    if call.done {
        out["done"] = json!(true);
    }
    out
}

#[test]
fn a_turn_starts_at_the_workers_start_else_the_owners_prompt_else_when_seen() {
    for case in common::kit("turn")["turnStart"].as_array().unwrap() {
        let mut chat = Chat::new();
        chat.apply(
            &json!({"type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "features": {},
            "groups": [], "topics": [{"id": "t", "title": "t", "state": "running", "master": false,
            "manager": false, "read": "0", "created_ms": 1, "muted": false, "kept": false,
            "ephemeral": false, "reload_pending": false}],
            "messages": case["messages"], "root_read": "0", "queues": []}),
        );
        let start = chat.turn_start(
            Some("t"),
            case["started"].as_i64(),
            case["seen"].as_i64().unwrap(),
        );
        assert_eq!(json!(start), case["start"], "{}", case["case"]);
    }
}

#[test]
fn a_working_line_shows_the_newest_call_in_flight_while_running() {
    let fixture = common::kit("turn");
    for case in fixture["topicTool"].as_array().unwrap() {
        let state = AgentState::parse(case["state"].as_str().unwrap());
        let got = models::topic_tool(state, &tools(&case["tools"])).map_or(
            Value::Null,
            |c| json!({"call": tool(&c.call), "others": c.others}),
        );
        assert_eq!(got, case["tool"], "{}", case["case"]);
    }
    for case in fixture["subagentTool"].as_array().unwrap() {
        let got = models::subagent_tool(&tools(&case["tools"])).map_or(Value::Null, |c| tool(&c));
        assert_eq!(got, case["tool"], "{}", case["case"]);
    }
}
