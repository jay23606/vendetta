//! Replays `fixtures/kit/transcript.json`: the view modes and the folded runs of tool calls.
mod common;

use serde_json::{Value, json};
use vendetta_kit::chat::{self, Chat};
use vendetta_kit::rows::{self, RowsOptions};
use vendetta_kit::transcript::ViewMode;

fn parts(parts: &[vendetta_app_wire::Part]) -> Vec<Value> {
    parts
        .iter()
        .map(|p| {
            let mut v = serde_json::to_value(p).unwrap();
            if let Some(run) = &p.run {
                v["run"]["parts"] =
                    json!(run.parts.iter().map(|t| t.text.clone()).collect::<Vec<_>>());
            }
            if p.edit.is_some() {
                v["edit"] = json!(p.edit.as_ref().map(|e| e.key.clone()));
            }
            v
        })
        .collect()
}

fn engine(messages: &Value) -> Chat {
    let mut chat = Chat::new();
    chat.apply(&json!({
        "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "groups": [], "topics": [], "root_read": "0", "queues": [],
        "features": {"personal_hub": false, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900},
        "messages": messages,
    }));
    chat
}

fn options_of(case: &Value, rows: usize) -> RowsOptions {
    RowsOptions {
        rows,
        show_thinking: false,
        show_tool_calls: true,
        show_live_diffs: true,
        fold_responses: case["foldResponses"].as_bool().unwrap_or(false),
        running: case["running"].as_bool().unwrap_or(false),
        mode: ViewMode::parse(case["mode"].as_str().unwrap()),
    }
}

#[test]
fn modes_show_and_fold_as_listed() {
    for case in common::kit("transcript")["cases"].as_array().unwrap() {
        let chat = engine(&case["messages"]);
        let list = chat.list(&chat::key(None));
        let drawn = rows::chat_rows(list, &options_of(case, 60));
        let shown: Vec<Value> = drawn
            .shown
            .iter()
            .map(|m| json!({"id": m.id, "text": m.text, "parts": parts(&m.parts)}))
            .collect();
        assert_eq!(json!(shown), case["expected"], "{}", case["name"]);
    }
}

/// A window of the newest rows never cuts a run, and counts what the chat draws.
#[test]
fn windows_keep_runs_whole_in_every_mode() {
    for case in common::kit("transcript")["windows"].as_array().unwrap() {
        let chat = engine(&case["messages"]);
        let list = chat.list(&chat::key(None));
        for expected in case["expected"].as_array().unwrap() {
            let options = options_of(
                &json!({"mode": expected["mode"]}),
                expected["rows"].as_u64().unwrap() as usize,
            );
            let start = rows::window_start(list, &options);
            assert_eq!(
                json!(start),
                expected["start"],
                "{} {expected}",
                case["name"]
            );
            let drawn = rows::chat_rows(list, &options);
            assert_eq!(
                drawn.rows.len(),
                expected["drawn"].as_u64().unwrap() as usize,
                "{} {expected}",
                case["name"]
            );
            assert_eq!(
                rows::row_count(list, 0, &options),
                expected["count"].as_u64().unwrap() as usize,
                "{} {expected}",
                case["name"]
            );
        }
    }
}

#[test]
fn a_live_questions_look_numbers_its_options() {
    for case in common::kit("transcript")["questions"].as_array().unwrap() {
        let mut message = json!({
            "id": "1", "from": "agent", "ts": 1, "kind": "text", "format": "question", "text": "Per key or per IP?", "rev": 1,
            "question": case["question"],
        });
        if case["buttons"].as_bool().unwrap_or(true) {
            message["buttons"] = json!([[{"text": "Per key", "data": "q:1:0"}]]);
        }
        let chat = engine(&json!([message]));
        let list = chat.list(&chat::key(None));
        let drawn = rows::chat_rows(list, &options_of(&json!({"mode": "normal"}), 60));
        let looks =
            vendetta_kit::row_look::looks(list, &drawn, vendetta_kit::row_look::day_of(&[0]));
        let look = serde_json::to_value(&looks[0]).unwrap();
        assert_eq!(
            look.get("options").unwrap_or(&json!([])),
            &case["options"],
            "{}",
            case["name"]
        );
        assert_eq!(
            look["submitsOnPick"].as_bool().unwrap_or(false),
            case["submitsOnPick"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn an_answer_reads_as_one_line() {
    for case in common::kit("transcript")["receipts"].as_array().unwrap() {
        let answered = serde_json::from_value(case["answered"].clone()).unwrap();
        assert_eq!(
            json!(vendetta_kit::question::receipt(&answered)),
            case["expected"]
        );
    }
}

#[test]
fn a_plan_is_one_bar() {
    for case in common::kit("transcript")["plans"].as_array().unwrap() {
        let plan = serde_json::from_value(case["progress"].clone()).unwrap();
        assert_eq!(
            json!(vendetta_kit::plan_bar::bar(&plan)),
            case["expected"],
            "{}",
            case["name"]
        );
    }
}

#[test]
fn waiting_messages_and_the_queue_are_cards() {
    for case in common::kit("transcript")["queued"].as_array().unwrap() {
        let mut chat = Chat::new();
        let queues = case.get("queue").map(|q| json!([q])).unwrap_or(json!([]));
        let messages: Vec<Value> = case["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                let mut m = m.clone();
                m["topic"] = json!("t");
                m
            })
            .collect();
        chat.apply(&json!({
            "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "groups": [], "topics": [], "root_read": "0", "queues": queues,
            "features": {"personal_hub": false, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900},
            "messages": messages,
        }));
        let queued = chat.queued(
            Some("t"),
            case["running"].as_bool().unwrap(),
            case["deliversNow"].as_bool().unwrap(),
        );
        assert_eq!(json!(queued), case["expected"], "{}", case["name"]);
    }
}
