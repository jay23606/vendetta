//! Whether a prompt the worker sent reached the transcript.

use super::Kit;
use crate::wire::{InputSeen, InputWatch};
use anyhow::Result;
use serde_json::Value;
use std::io::{BufRead, Read, Seek, SeekFrom};

/// The most of a transcript one look reads.
const MAX_READ: u64 = 4 * 1024 * 1024;

/// What a prompt's text is known by while the worker waits for it to land.
pub fn input_digest(text: &str) -> u64 {
    crate::hash_bytes(text.trim().as_bytes())
}

/// Whether the transcript past `watch.offset` has a user-input record whose
/// text has `watch.digest`, or one of a turn stopped before it, and the offset
/// past its last whole line read.
pub(super) fn user_input_since(kit: &Kit, watch: &InputWatch) -> Result<InputSeen> {
    let mut file = std::fs::File::open(&watch.path)?;
    let length = file.metadata()?.len();
    // A transcript rewritten shorter is read again from its start.
    let offset = if length < watch.offset {
        0
    } else {
        watch.offset
    };
    file.seek(SeekFrom::Start(offset))?;
    let mut reader = std::io::BufReader::new(file.take(MAX_READ));
    let mut at = offset;
    let mut line = Vec::new();
    let mut stopped = false;
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if read == 0 || line.last() != Some(&b'\n') {
            return Ok(InputSeen {
                found: false,
                stopped,
                offset: at,
            });
        }
        at += read as u64;
        let Ok(record) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if kit
            .user_text(&record)
            .is_some_and(|text| holds(&text, watch.digest, kit.joins_queued()))
        {
            return Ok(InputSeen {
                found: true,
                stopped: false,
                offset: at,
            });
        }
        stopped |= kit.stops_turn(&record);
    }
}

/// Lines of a joined record looked through for a prompt.
const MAX_JOINED_LINES: usize = 64;

/// Whether `text` is the prompt with `digest`, or, `joined` (prompts queued
/// behind a turn recorded as one, line by line), holds it as a run of its lines.
fn holds(text: &str, digest: u64, joined: bool) -> bool {
    if input_digest(text) == digest {
        return true;
    }
    if !joined {
        return false;
    }
    let lines: Vec<&str> = text.lines().take(MAX_JOINED_LINES).collect();
    (0..lines.len()).any(|start| {
        (start + 1..=lines.len()).any(|end| input_digest(&lines[start..end].join("\n")) == digest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_joined_record_holds_each_prompt_it_joined() {
        let joined = "are u using it\nare u using it\nline one\nline two";
        assert!(holds(joined, input_digest("are u using it"), true));
        assert!(holds(joined, input_digest("line one\nline two"), true));
        assert!(holds(joined, input_digest(joined), false));
        assert!(!holds(joined, input_digest("are u using it"), false));
        assert!(!holds(joined, input_digest("never sent"), true));
    }

    #[test]
    fn input_digest_matches_prompts_with_trailing_backslash_and_guard_space() {
        assert_eq!(input_digest(r"foo\ "), input_digest(r"foo\"));
        assert_eq!(input_digest("foo\\\n "), input_digest("foo\\\n"));
    }
}
