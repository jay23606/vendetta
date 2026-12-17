//! wasm exports of the mark draft model (`mark_draft.rs`), JSON in and out.
use crate::mark_draft::{self, DraftMark, GroupMessage};
use crate::subtitles::KitCue;
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

fn read<T: serde::de::DeserializeOwned>(json: &str) -> Option<T> {
    serde_json::from_str(json).ok()
}

/// The draft's mark IDs in numbering order, as JSON.
#[wasm_bindgen(js_name = markDraftOrder)]
pub fn mark_draft_order(blobs: &str, marks: &str) -> String {
    let (Some(blobs), Some(mut marks)) =
        (read::<Vec<String>>(blobs), read::<Vec<DraftMark>>(marks))
    else {
        return "[]".to_owned();
    };
    mark_draft::renumber(&blobs, &mut marks);
    let ids: Vec<String> = marks.into_iter().map(|m| m.id).collect();
    serde_json::to_string(&ids).unwrap_or_default()
}

/// The pictures to send for JSON wire marks, as JSON.
#[wasm_bindgen(js_name = markDraftPictures)]
pub fn mark_draft_pictures(marks: &str, audio: &str) -> String {
    let pictures = match (
        read::<Vec<vendetta_app_wire::Mark>>(marks),
        read::<Vec<String>>(audio),
    ) {
        (Some(marks), Some(audio)) => mark_draft::pictures(&marks, &audio),
        _ => Vec::new(),
    };
    serde_json::to_string(&pictures).unwrap_or_default()
}

#[wasm_bindgen(js_name = markDraftProblem)]
pub fn mark_draft_problem(marks: &str, media: &str, cues: &str) -> Option<String> {
    let (Some(marks), Some(media), Some(cues)) = (
        read::<Vec<DraftMark>>(marks),
        read::<Vec<vendetta_app_wire::BlobRef>>(media),
        read::<BTreeMap<String, Vec<KitCue>>>(cues),
    ) else {
        return Some("These marks can't be read.".to_owned());
    };
    mark_draft::problem(&marks, &media, &cues)
}

/// At most this many marks, marked pictures, and note scalars a send.
#[wasm_bindgen(js_name = markDraftLimits)]
pub fn mark_draft_limits() -> Vec<u32> {
    vec![
        mark_draft::MAX_MARKS as u32,
        mark_draft::MAX_PICTURES as u32,
        crate::marks::MAX_NOTE as u32,
    ]
}

/// Each message's reply group, in order, as JSON.
#[wasm_bindgen(js_name = markGroups)]
pub fn mark_groups(messages: &str) -> String {
    let groups = read::<Vec<GroupMessage>>(messages)
        .map(|m| mark_draft::groups(&m))
        .unwrap_or_default();
    serde_json::to_string(&groups).unwrap_or_default()
}
