//! UniFFI exports of the mark draft model (`mark_draft.rs`); marks, media
//! and cues go as the wire's JSON.
use crate::mark_draft::{self, DraftMark, GroupMessage, KitMarkPicture};
use crate::subtitles::KitCue;
use std::collections::BTreeMap;

fn read<T: serde::de::DeserializeOwned>(json: &str) -> Option<T> {
    serde_json::from_str(json).ok()
}

/// The draft's mark IDs in the order they are numbered, 1 first. `marks`:
/// JSON draft marks (the wire's fields, `id`, `seq`, `spoken`).
#[uniffi::export]
pub fn mark_draft_order(blobs: Vec<String>, marks: String) -> Vec<String> {
    let Some(mut marks) = read::<Vec<DraftMark>>(&marks) else {
        return Vec::new();
    };
    mark_draft::renumber(&blobs, &mut marks);
    marks.into_iter().map(|m| m.id).collect()
}

/// The pictures to send for `marks` (JSON wire marks).
#[uniffi::export]
pub fn mark_draft_pictures(marks: String, audio: Vec<String>) -> Vec<KitMarkPicture> {
    read::<Vec<vendetta_app_wire::Mark>>(&marks)
        .map(|marks| mark_draft::pictures(&marks, &audio))
        .unwrap_or_default()
}

/// Why the draft's marks can't be sent, else none: JSON draft marks, the
/// reply's blobs as the wire has them, and loaded cues by track.
#[uniffi::export]
pub fn mark_draft_problem(marks: String, media: String, cues: String) -> Option<String> {
    let (Some(marks), Some(media), Some(cues)) = (
        read::<Vec<DraftMark>>(&marks),
        read::<Vec<vendetta_app_wire::BlobRef>>(&media),
        read::<BTreeMap<String, Vec<KitCue>>>(&cues),
    ) else {
        return Some("These marks can't be read.".to_owned());
    };
    mark_draft::problem(&marks, &media, &cues)
}

/// At most this many marks, marked pictures, and note scalars a send.
#[uniffi::export]
pub fn mark_draft_limits() -> Vec<u32> {
    vec![
        mark_draft::MAX_MARKS as u32,
        mark_draft::MAX_PICTURES as u32,
        crate::marks::MAX_NOTE as u32,
    ]
}

/// Each message's reply group, in order.
#[uniffi::export]
pub fn mark_groups(messages: Vec<GroupMessage>) -> Vec<String> {
    mark_draft::groups(&messages)
}
