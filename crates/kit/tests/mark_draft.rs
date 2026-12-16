//! Replays `fixtures/kit/mark_draft.json`: numbering, pictures, the checks
//! before a send, and which messages make one reply.
mod common;

use std::collections::BTreeMap;
use vendetta_app_wire::{BlobRef, Mark};
use vendetta_kit::mark_draft::{self, DraftMark, GroupMessage};

fn from<T: serde::de::DeserializeOwned>(value: &serde_json::Value) -> T {
    serde_json::from_value(value.clone()).unwrap()
}

#[test]
fn marks_number_by_media_then_time_then_creation() {
    let cases = common::kit("mark_draft");
    for case in cases["order"].as_array().unwrap() {
        let blobs: Vec<String> = from(&case["blobs"]);
        let mut marks: Vec<DraftMark> = from(&case["marks"]);
        mark_draft::renumber(&blobs, &mut marks);
        let ids: Vec<&str> = marks.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, from::<Vec<String>>(&case["ids"]), "{case}");
        assert!(
            marks
                .iter()
                .enumerate()
                .all(|(i, m)| m.mark.number == i as u32 + 1)
        );
    }
}

#[test]
fn pictures_hold_each_photo_and_frame_once() {
    let cases = common::kit("mark_draft");
    for case in cases["pictures"].as_array().unwrap() {
        let marks: Vec<Mark> = from(&case["marks"]);
        let audio: Vec<String> = from(&case["audio"]);
        let got = serde_json::to_value(mark_draft::pictures(&marks, &audio)).unwrap();
        assert_eq!(got, case["pictures"], "{case}");
    }
}

#[test]
fn problems_read_as_vendetta_refuses() {
    let cases = common::kit("mark_draft");
    let media: Vec<BlobRef> = from(&cases["media"]);
    for case in cases["problem"].as_array().unwrap() {
        let marks: Vec<DraftMark> = case["marks"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, mark)| {
                let mut mark = mark.clone();
                mark["id"] = format!("m{i}").into();
                mark["seq"] = (i + 1).into();
                mark["number"] = (i + 1).into();
                from(&mark)
            })
            .collect();
        let got = mark_draft::problem(&marks, &media, &BTreeMap::new());
        assert_eq!(got.as_deref(), case["problem"].as_str(), "{case}");
    }
    let many: Vec<DraftMark> = (1..=21)
        .map(|i| {
            from(
                &serde_json::json!({"id": format!("m{i}"), "seq": i, "number": i, "blob": "m-p",
                "rect": {"x": 0, "y": 0, "w": 0.5, "h": 0.5}}),
            )
        })
        .collect();
    assert_eq!(
        mark_draft::problem(&many, &media, &BTreeMap::new()).as_deref(),
        Some("At most 20 marks.")
    );
}

#[test]
fn media_alone_after_a_reply_joins_it() {
    let cases = common::kit("mark_draft");
    for case in cases["groups"].as_array().unwrap() {
        let messages: Vec<GroupMessage> = from(&case["messages"]);
        assert_eq!(
            mark_draft::groups(&messages),
            from::<Vec<String>>(&case["groups"]),
            "{case}"
        );
    }
}
