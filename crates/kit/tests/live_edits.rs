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
            running: true,
            mode: vendetta_kit::transcript::ViewMode::All,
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
    assert_eq!(json!(held.tool_keys), case["expected"]["marks"]);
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

fn edit_only(extra: Value) -> Value {
    let mut message = json!({
        "id": "1", "from": "agent", "ts": 1, "kind": "text", "format": "progress", "text": "", "rev": 1,
    });
    message
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    message
}

#[test]
fn a_response_with_only_an_edit_is_not_blank() {
    let case = &fixture("live_edits")["cases"][0];
    let chat = engine(&case["messages"]);
    let options = RowsOptions {
        rows: 60,
        show_thinking: true,
        show_tool_calls: false,
        show_live_diffs: true,
        running: true,
        mode: vendetta_kit::transcript::ViewMode::All,
    };
    let drawn = rows::chat_rows(chat.list(&chat::key(None)), &options);
    let with_edits: Vec<_> = drawn
        .shown
        .iter()
        .filter(|m| m.step && !m.edits.is_empty())
        .collect();
    assert!(!with_edits.is_empty());
    assert!(with_edits.iter().all(|m| !m.is_blank()));
}

#[test]
fn a_mark_outside_any_response_is_never_shown_or_saved() {
    let chat = engine(&json!([edit_only(
        json!({"text": "\n\n⏺ Edit(a.rs)\u{FDD1}kone\u{FDD1}"})
    )]));
    let list = chat.list(&chat::key(None));
    assert!(!list[0].text.contains('\u{FDD1}'), "{:?}", list[0].text);
    assert!(!chat.save_chat(&chat::key(None)).contains("kone"));
}

#[test]
fn a_chat_saved_with_marks_loads_without_them_and_keeps_its_keys() {
    let running = edit_only(json!({"responses": ["Looking.\n\n⏺ Bash(ls)", "Weighing it"]}));
    let reply = json!({
        "id": "2", "from": "agent", "ts": 2, "kind": "text", "format": "markdown", "text": "⏺ Read(a.rs)",
    });
    // As a build saved them whose kit did not know the marks.
    let saved = engine(&json!([running, reply]))
        .save_chat(&chat::key(None))
        .replace("Bash(ls)", "Bash(ls)\u{FDD1}kone\u{FDD1}")
        .replace("Read(a.rs)", "Read(a.rs)\u{FDD1}ktwo\u{FDD1}");
    assert_eq!(saved.matches('\u{FDD1}').count(), 4);
    let mut chat = Chat::new();
    assert!(chat.load_chat(&chat::key(None), &saved));
    let list = chat.list(&chat::key(None));
    assert_eq!(
        json!(list[0].responses),
        json!(["Looking.\n\n⏺ Bash(ls)", "Weighing it"])
    );
    assert_eq!(json!(list[0].tool_keys), json!([[0, 2, "kone"]]));
    assert_eq!(list[1].text, "⏺ Read(a.rs)");
    // The next save holds the keys beside the text, for every opening after it.
    let again = reopened(&chat);
    assert_eq!(again.list(&chat::key(None))[0].tool_keys, list[0].tool_keys);
}

/// The chat as the app holds it after saving it, closing, and opening again.
fn reopened(chat: &Chat) -> Chat {
    let saved = chat.save_chat(&chat::key(None));
    assert!(!saved.contains('\u{FDD1}'), "{saved}");
    let mut opened = Chat::new();
    assert!(opened.load_meta(&chat.save_meta()));
    assert!(opened.load_chat(&chat::key(None), &saved));
    opened
}

#[test]
fn a_reopened_turn_keeps_its_lines_keys_as_it_grows() {
    let keys = |chat: &Chat| json!(chat.list(&chat::key(None))[0].tool_keys);
    let mark = '\u{FDD1}';
    let chat = engine(&json!([edit_only(json!({
        "responses": [format!("Looking.\n\n⏺ Bash(ls){mark}k0123456789ab{mark}"), "Weighing it"],
    }))]));
    let mut chat = reopened(&chat);
    assert_eq!(keys(&chat), json!([[0, 2, "k0123456789ab"]]));
    chat.apply(&json!({
        "type": "progress", "seq": 2, "id": "1", "base": 1, "rev": 2, "from": 1, "same": ["x"], "edited": 5,
        "responses": [format!("⏺ Read(a.rs){mark}kba9876543210{mark}")],
    }));
    let grown = json!([[0, 2, "k0123456789ab"], [1, 0, "kba9876543210"]]);
    assert_eq!(keys(&chat), grown);
    let chat = reopened(&reopened(&chat));
    assert_eq!(keys(&chat), grown);
    let options = RowsOptions {
        rows: 60,
        show_thinking: true,
        show_tool_calls: true,
        show_live_diffs: true,
        running: false,
        mode: vendetta_kit::transcript::ViewMode::All,
    };
    let drawn = rows::chat_rows(chat.list(&chat::key(None)), &options);
    let opens: Vec<_> = drawn
        .shown
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| Some((part.text.as_str(), part.key.as_deref()?)))
        .collect();
    assert_eq!(
        opens,
        [
            ("⏺ Bash(ls)", "k0123456789ab"),
            ("⏺ Read(a.rs)", "kba9876543210")
        ]
    );
}

#[test]
fn a_mark_in_what_someone_wrote_hides_none_of_their_words() {
    let mark = '\u{FDD1}';
    for (written, shown) in [
        (
            format!("The mark {mark} brackets a key, then more words."),
            "The mark  brackets a key, then more words.",
        ),
        (
            format!("{mark}k1{mark} opens a line\nand {mark}Some words{mark}"),
            "k1 opens a line\nand Some words",
        ),
        (format!("half {mark}k1\nnext"), "half k1\nnext"),
        (
            format!("a {mark} then ⏺ Bash(ls){mark}k1{mark}"),
            "a  then ⏺ Bash(ls)",
        ),
    ] {
        let chat = engine(&json!([
            {"id": "1", "from": "owner", "ts": 1, "kind": "text", "format": "plain", "text": written},
            {"id": "2", "from": "agent", "ts": 2, "kind": "text", "format": "markdown", "text": written},
            {"id": "3", "from": "agent", "ts": 3, "kind": "text", "format": "progress", "text": "", "responses": [written]},
        ]));
        let list = chat.list(&chat::key(None));
        assert_eq!(list[0].text, shown);
        assert_eq!(list[1].text, shown);
        assert_eq!(list[2].responses.as_ref().unwrap()[0], shown);
        // Nor are they saved as a key.
        assert!(list[2].tool_keys.iter().all(|(.., key)| key == "k1"));
    }
}

#[test]
fn a_status_for_a_change_never_held_adds_no_card() {
    let case = &fixture("live_edits")["delta"];
    let mut before = case["before"].clone();
    before["edits"] = json!([]);
    let mut chat = engine(&json!([before]));
    let mut frame = case["frame"].clone();
    frame["edits"] = json!([{"key": "kb2", "status": "applied"}]);
    chat.apply(&frame);
    let list = chat.list(&chat::key(None));
    assert!(list[0].edits.is_empty(), "{:?}", list[0].edits);
}

#[test]
fn parts_keep_text_tools_and_cards_in_the_order_they_were_made() {
    for case in fixture("tool_parts")["cases"].as_array().unwrap() {
        let chat = engine(&case["messages"]);
        let list = chat.list(&chat::key(None));
        let options = RowsOptions {
            rows: 60,
            show_thinking: true,
            show_tool_calls: case["showToolCalls"].as_bool().unwrap(),
            show_live_diffs: case["showLiveDiffs"].as_bool().unwrap(),
            running: true,
            mode: vendetta_kit::transcript::ViewMode::All,
        };
        let drawn = rows::chat_rows(list, &options);
        let parts: Vec<Value> = drawn
            .shown
            .iter()
            .filter(|m| m.step)
            .map(|m| json!(m.parts))
            .collect();
        assert_eq!(json!(parts), case["expected"]["parts"], "{}", case["name"]);
    }
}
