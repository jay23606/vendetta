//! A Claude conversation's title: the `custom-title` its owner or a launch
//! gave it, else the `ai-title` Claude wrote. Claude appends both to the
//! transcript again and again, a given name right before its own title, so
//! its last part holds them.

use serde::Deserialize;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

/// How far from the transcript's end titles are looked for: Claude keeps them
/// within its last 64 KiB; one long record after them may push them further.
const TAILS: [u64; 2] = [256 * 1024, 2 * 1024 * 1024];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    #[serde(rename = "type")]
    kind: String,
    session_id: Option<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
}

/// The title conversation `id` holds in its transcript `file`.
pub(crate) fn conversation_title(file: &mut File, id: &str) -> Option<String> {
    let length = file.metadata().ok()?.len();
    for tail in TAILS {
        let title = title_in(file, length.saturating_sub(tail), tail, id);
        if title.is_some() || tail >= length {
            return title;
        }
    }
    None
}

/// The title in the complete lines of the `limit` bytes from `start`; a line
/// cut at either end is no record. An `ai-title` right after the cut is not
/// taken: the line cut may be the name given over it.
fn title_in(file: &mut File, start: u64, limit: u64, id: &str) -> Option<String> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    let whole = match start {
        0 => &bytes[..],
        _ => &bytes[bytes.iter().position(|byte| *byte == b'\n')? + 1..],
    };
    let mut written = None;
    // The last `custom-title` decides: a blank one takes a given name back.
    let mut unnamed = false;
    let mut lines = whole.split(|byte| *byte == b'\n').rev().peekable();
    while let Some(line) = lines.next() {
        // Every other record is left unparsed.
        if !line.windows(7).any(|part| part == b"-title\"") {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Record>(line) else {
            continue;
        };
        if record.session_id.as_deref() != Some(id) {
            continue;
        }
        let title = |title: Option<String>| title.filter(|title| !title.trim().is_empty());
        match record.kind.as_str() {
            "custom-title" if !unnamed => match title(record.custom_title) {
                Some(title) => return Some(title),
                None => unnamed = true,
            },
            "ai-title" if written.is_none() && (start == 0 || lines.peek().is_some()) => {
                written = title(record.ai_title);
            }
            _ => {}
        }
    }
    written
}
