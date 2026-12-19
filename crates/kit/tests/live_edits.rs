//! Replays `fixtures/kit/live_edits.json`: a running turn's live edits, the
//! diff cards a chat draws in place of their tool lines, and a delta's change.
mod common;

use serde_json::{Value, json};
use vendetta_kit::chat::{self, Chat};
use vendetta_kit::rows::{self, RowsOptions};

use common::kit as fixture;

fn engine(messages: &Value) -> Chat {
    let mut chat = Chat::new();
    chat.apply(&json!({
        "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "groups": [], "topics": [], "root_read": "0", "queues": [],
        "features": {"personal_hub": false, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900},
        "messages": messages,
    }));
    chat
}

#[test]
fn cards_stand_where_their_tool_lines_were() {
    for case in fixture("live_edits")["cases"].as_array().unwrap() {
        let chat = engine(&case["messages"]);
        let list = chat.list(&chat::key(None));
        let options = RowsOptions {
            rows: 60,
            show_thinking: true,
            show_tool_calls: case["showToolCalls"].as_bool().unwrap(),
            show_live_diffs: case["showLiveDiffs"].as_bool().unwrap(),
            fold_responses: false,
            running: true,
        };
        let drawn = rows::chat_rows(list, &options);
        let shown: Vec<Value> = drawn
            .shown
            .iter()
            .filter(|m| m.step)
            .map(|m| {
                json!({
                    "id": m.id,
                    "text": m.text,
                    "edits": m.edits.iter().map(|e| &e.key).collect::<Vec<_>>(),
                    "paths": m.edits.iter().flat_map(|e| e.files.iter().map(|f| &f.path)).collect::<Vec<_>>(),
                })
            })
            .collect();
        assert_eq!(json!(shown), case["expected"]["shown"], "{}", case["name"]);
    }
}

#[test]
fn a_delta_adds_responses_and_settles_statuses() {
    let case = &fixture("live_edits")["delta"];
    let mut chat = engine(&json!([case["before"]]));
    chat.apply(&case["frame"]);
    let list = chat.list(&chat::key(None));
    let held = &list[0];
    let edits: Vec<Value> = held
        .edits
        .iter()
        .map(|e| json!([e.key, e.status, e.files.len()]))
        .collect();
    assert_eq!(json!(edits), case["expected"]["edits"]);
    assert_eq!(json!(held.edit_marks), case["expected"]["marks"]);
    assert_eq!(json!(held.responses), case["expected"]["responses"]);
}

#[test]
fn a_saved_chat_holds_no_edits() {
    let case = &fixture("live_edits")["cases"][0];
    let chat = engine(&case["messages"]);
    let saved = chat.save_chat(&chat::key(None));
    assert!(!saved.contains("let n = 2"), "{saved}");
    assert!(!saved.contains('\u{FDD1}'));
}
