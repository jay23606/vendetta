//! An omp transcript's session header, what names its conversation and
//! working directory, and where its history shows a turn interrupted, failed or answered
//! with an image alone.

use crate::Omp;
use std::fs::{self, File};

#[test]
fn session_header_requires_a_complete_record_on_the_opened_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original.jsonl");
    let exact = serde_json::json!({"type":"session","id":"exact","cwd":dir.path()});
    fs::write(&path, exact.to_string()).unwrap();
    assert!(vendetta_harness::session_metadata(&Omp, &path, "exact").is_none());
    fs::write(&path, format!("{exact}\n")).unwrap();
    let mut opened = File::open(&path).unwrap();
    let replacement = dir.path().join("replacement.jsonl");
    fs::write(
        &replacement,
        format!(
            "{}\n",
            serde_json::json!({"type":"session","id":"other","cwd":dir.path()})
        ),
    )
    .unwrap();
    fs::rename(replacement, &path).unwrap();
    assert_eq!(
        vendetta_harness::session_metadata_file(&Omp, &mut opened, "exact"),
        Some(("exact".into(), dir.path().to_string_lossy().into_owned()))
    );
    assert!(vendetta_harness::session_metadata(&Omp, &path, "exact").is_none());
}

#[test]
fn an_interrupted_turn_is_marked_where_hidden_input_is_asked_for() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stopped.jsonl");
    let records = [
        json!({"type":"session","id":"stopped","cwd":dir.path()}),
        json!({"type":"message","id":"a","message":{"role":"user",
            "content":[{"type":"text","text":"Fix it"}]}}),
        json!({"type":"message","id":"b","message":{"role":"assistant","content":[],
            "stopReason":"aborted","errorMessage":"Operation aborted"}}),
    ];
    let text: String = records.iter().map(|record| format!("{record}\n")).collect();
    fs::write(&path, text).unwrap();
    let harness = vendetta_harness::testing::harness(&Omp);
    let shown = |hidden| {
        let content = vendetta_harness::wire::HistoryContent {
            responses: false,
            reasoning: false,
            hidden,
        };
        vendetta_harness::testing::history_of(harness, "stopped", Some(&path), 10, content)
            .unwrap()
            .unwrap()
            .iter()
            .map(|entry| (entry.text.clone(), entry.interrupted))
            .collect::<Vec<_>>()
    };
    let prompt = ("Fix it".to_owned(), false);
    assert_eq!(shown(false), std::slice::from_ref(&prompt));
    assert_eq!(shown(true), [prompt, (String::new(), true)]);
}

/// What the history of a session with `records` shows: with `hidden`, each entry's text, whether
/// it is an error, and whether it names a reply's record.
fn shown(records: &[serde_json::Value], hidden: bool) -> Vec<(String, bool, bool)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shown.jsonl");
    let header = serde_json::json!({"type":"session","id":"shown","cwd":dir.path()});
    let lines = std::iter::once(&header).chain(records);
    let text: String = lines.map(|record| format!("{record}\n")).collect();
    fs::write(&path, text).unwrap();
    let content = vendetta_harness::wire::HistoryContent {
        responses: false,
        reasoning: false,
        hidden,
    };
    let harness = vendetta_harness::testing::harness(&Omp);
    vendetta_harness::testing::history_of(harness, "shown", Some(&path), 10, content)
        .unwrap()
        .unwrap()
        .iter()
        .map(|entry| (entry.text.clone(), entry.error, entry.record.is_some()))
        .collect()
}

#[test]
fn a_failed_turn_is_marked_where_hidden_input_is_asked_for_unless_the_agent_works_on() {
    use serde_json::json;
    let prompt = json!({"type":"message","id":"a","message":{"role":"user",
        "content":[{"type":"text","text":"Fix it"}]}});
    let failed = json!({"type":"message","id":"b","message":{"role":"assistant","content":[],
        "stopReason":"error","errorMessage":"PRIVATE_LIMIT"}});
    let answer = json!({"type":"message","id":"c","message":{"role":"assistant",
        "content":[{"type":"text","text":"Fixed"}],"stopReason":"stop"}});
    let asked = ("Fix it".to_owned(), false, false);
    let turn = [prompt, failed, answer];
    assert_eq!(shown(&turn[..2], false), std::slice::from_ref(&asked));
    let error = (String::new(), true, false);
    assert_eq!(shown(&turn[..2], true), [asked.clone(), error]);
    assert_eq!(
        shown(&turn, true),
        [asked, ("Fixed".to_owned(), false, true)]
    );
}

#[test]
fn an_answer_of_images_alone_is_shown_where_hidden_input_is_asked_for() {
    use serde_json::json;
    let turn = [
        json!({"type":"message","id":"a","message":{"role":"user",
            "content":[{"type":"text","text":"Draw it"}]}}),
        json!({"type":"message","id":"b","message":{"role":"assistant","stopReason":"stop",
            "content":[{"type":"image","mimeType":"image/png","data":"iVBORw0KGgo="}]}}),
    ];
    let asked = ("Draw it".to_owned(), false, false);
    assert_eq!(shown(&turn, false), std::slice::from_ref(&asked));
    assert_eq!(shown(&turn, true), [asked, (String::new(), false, true)]);
}
