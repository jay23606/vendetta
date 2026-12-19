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

#[test]
fn modes_show_and_fold_as_listed() {
    let print = std::env::var_os("PRINT_TRANSCRIPT").is_some();
    let mut collected: Vec<Value> = Vec::new();
    for case in common::kit("transcript")["cases"].as_array().unwrap() {
        let mut chat = Chat::new();
        chat.apply(&json!({
            "type": "snapshot", "epoch": "e", "seq": 1, "device": "d", "groups": [], "topics": [], "root_read": "0", "queues": [],
            "features": {"personal_hub": false, "narration": false, "narration_rewrite": false, "voice_max_seconds": 900},
            "messages": case["messages"],
        }));
        let list = chat.list(&chat::key(None));
        let options = RowsOptions {
            rows: 60,
            show_thinking: case["showThinking"].as_bool().unwrap_or(false),
            show_tool_calls: true,
            show_live_diffs: true,
            fold_responses: false,
            running: case["running"].as_bool().unwrap_or(false),
            mode: ViewMode::parse(case["mode"].as_str().unwrap()),
        };
        let drawn = rows::chat_rows(list, &options);
        let shown: Vec<Value> = drawn
            .shown
            .iter()
            .map(|m| json!({"id": m.id, "text": m.text, "parts": parts(&m.parts)}))
            .collect();
        if print {
            println!(
                "== {}\n{}",
                case["name"],
                serde_json::to_string_pretty(&shown).unwrap()
            );
            collected.push(json!(shown));
            continue;
        }
        assert_eq!(json!(shown), case["expected"], "{}", case["name"]);
    }
    if print {
        std::fs::write(
            "/tmp/transcript-expected.json",
            serde_json::to_string(&collected).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn question_options_number_and_digits_answer() {
    use vendetta_kit::question;
    for case in common::kit("transcript")["questions"].as_array().unwrap() {
        let card = serde_json::from_value(case["question"].clone()).unwrap();
        if let Some(expected) = case.get("options") {
            assert_eq!(
                &json!(question::options(&card)),
                expected,
                "{}",
                case["name"]
            );
        }
        for (digit, expected) in case["digits"].as_object().unwrap() {
            let got = question::answer_for_digit(&card, digit.parse().unwrap());
            assert_eq!(&json!(got), expected, "{} digit {digit}", case["name"]);
        }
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
            "t",
            case["running"].as_bool().unwrap(),
            case["deliversNow"].as_bool().unwrap(),
        );
        assert_eq!(json!(queued), case["expected"], "{}", case["name"]);
    }
}
