//! Replays `fixtures/kit/upload.json`: which attachments upload, and an
//! upload's course from the statuses Vendetta answers.
mod common;

use serde_json::Value;
use vendetta_kit::upload::{self, Upload, UploadStep};

#[test]
fn which_files_upload_and_as_what() {
    let cases = common::kit("upload");
    for case in cases["video_mime"].as_array().unwrap() {
        let mime = upload::video_mime(
            case["name"].as_str().unwrap(),
            case["mime"].as_str().unwrap(),
        );
        assert_eq!(mime, case["as"].as_str(), "{case}");
    }
    for case in cases["uploads"].as_array().unwrap() {
        let goes = upload::uploads(
            case["kind"].as_str().unwrap(),
            case["size"].as_i64().unwrap(),
        );
        assert_eq!(goes, case["uploads"].as_bool().unwrap(), "{case}");
    }
}

fn matches(step: &UploadStep, want: &Value) -> bool {
    let got = serde_json::to_value(step).unwrap();
    if got["kind"] != want["kind"] {
        return false;
    }
    match step {
        UploadStep::Send { frame } => {
            let frame: Value = serde_json::from_str(frame).unwrap();
            frame["type"] == want["type"]
        }
        _ => want
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, value)| &got[key] == value),
    }
}

#[test]
fn an_upload_goes_from_what_vendetta_holds() {
    for course in common::kit("upload")["courses"].as_array().unwrap() {
        let size = course["size"].as_i64().unwrap();
        let (mut upload, first) = Upload::new("u", "video", "video/mp4", size, Some("a.mp4"), 0);
        let UploadStep::Send { frame } = &first else {
            panic!()
        };
        assert!(frame.contains("\"file_name\":\"a.mp4\""));
        for turn in course["turns"].as_array().unwrap() {
            // The app's clock at the answer, in ms.
            let now = turn.get(2).and_then(Value::as_i64).unwrap_or(0);
            let step = match &turn[0] {
                Value::String(resume) if resume == "resume" => upload.resume(),
                Value::Null => upload.status(None, now),
                status => upload.status(Some(&status.to_string()), now),
            };
            assert!(
                matches(&step, &turn[1]),
                "{}: {step:?}, wanted {}",
                course["name"],
                turn[1]
            );
            if let UploadStep::Read { offset, length } = step {
                let UploadStep::Send { frame } = upload.piece(offset, length, "AA==") else {
                    panic!()
                };
                assert!(frame.contains("upload_chunk"));
            }
        }
    }
}
