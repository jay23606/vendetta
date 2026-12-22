//! A running turn's live edits in its responses: the keys that tie a tool line
//! to its `wire::LiveEdit`, and what a chat shows with or without them.

use std::borrow::Cow;
use vendetta_app_wire::{EDIT_MARK, LiveEdit, Part, PartKind};

/// A line without the key it ends in, and that key: a mark, `k` with letters
/// and digits, a mark, at the line's very end. Anything else is someone's words.
fn keyed(line: &str) -> Option<(&str, &str)> {
    let (rest, key) = line.strip_suffix(EDIT_MARK)?.rsplit_once(EDIT_MARK)?;
    let named = key.starts_with('k')
        && (2..=32).contains(&key.len())
        && key.bytes().all(|byte| byte.is_ascii_alphanumeric());
    named.then_some((rest, key))
}

/// A response's text without its edit marks, and the keys its lines
/// carried: `(line index, key)`. A mark that brackets no key at a line's end
/// goes alone, never the words around it.
pub fn split(text: &str) -> (Cow<'_, str>, Vec<(u32, String)>) {
    if !text.contains(EDIT_MARK) {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut keys = Vec::new();
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let words = match keyed(line) {
            Some((words, key)) => {
                keys.push((index as u32, key.to_owned()));
                words
            }
            None => line,
        };
        out.extend(words.split(EDIT_MARK));
    }
    (Cow::Owned(out), keys)
}

/// Strips every mark from `responses` (the first is response `first`),
/// giving what they named as `(response, line, key)`.
pub fn strip(responses: &mut [String], first: u32) -> Vec<(u32, u32, String)> {
    let mut marks = Vec::new();
    for (index, text) in responses.iter_mut().enumerate() {
        if !text.contains(EDIT_MARK) {
            continue;
        }
        let (clean, keys) = split(text);
        marks.extend(
            keys.into_iter()
                .map(|(line, key)| (first + index as u32, line, key)),
        );
        *text = clean.into_owned();
    }
    marks
}

/// The held `edits` response `index`'s marks name, in order, and the line
/// each one's tool line is on.
pub fn shown(
    index: u32,
    marks: &[(u32, u32, String)],
    held: &[LiveEdit],
) -> (Vec<LiveEdit>, Vec<u32>) {
    let mut edits: Vec<LiveEdit> = Vec::new();
    let mut lines = Vec::new();
    for (_, line, key) in marks.iter().filter(|(response, ..)| *response == index) {
        if let Some(edit) = held.iter().find(|edit| &edit.key == key)
            && !edits.iter().any(|seen| &seen.key == key)
        {
            edits.push(edit.clone());
            lines.push(*line);
        }
    }
    (edits, lines)
}

/// `text` without the lines at `lines`, blank lines they leave collapsed.
pub fn without_lines(text: &str, lines: &[u32]) -> String {
    if lines.is_empty() {
        return text.to_owned();
    }
    let mut kept: Vec<&str> = Vec::new();
    for (index, line) in text.split('\n').enumerate() {
        if lines.contains(&(index as u32)) {
            continue;
        }
        if line.trim().is_empty()
            && kept.last().is_none_or(|last| last.trim().is_empty())
            && index > 0
        {
            continue;
        }
        kept.push(line);
    }
    kept.join("\n").trim_matches(['\n', '\r', ' ']).to_owned()
}

/// A shown response in the order the agent made it: its text, each keyed
/// tool line (`keys`: `(response, line, key)`, those of this response) and
/// each held edit among them. `show_tools` off drops tool lines, those with
/// a key too; `show_diffs` off draws an edit's line as any tool line.
pub fn parts(
    text: &str,
    keys: &[(u32, u32, String)],
    edits: &[LiveEdit],
    show_tools: bool,
    show_diffs: bool,
) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let flush = |run: &mut Vec<&str>, parts: &mut Vec<Part>| {
        let joined = run.join("\n");
        run.clear();
        let joined = if show_tools {
            joined
        } else {
            crate::markdown::without_tool_calls(&joined)
        };
        let joined = joined.trim_matches(['\n', '\r', ' ']);
        if !joined.is_empty() {
            parts.push(Part {
                kind: PartKind::Text,
                text: joined.to_owned(),
                key: None,
                edit: None,
                run: None,
            });
        }
    };
    for (index, line) in text.split('\n').enumerate() {
        let Some((_, _, key)) = keys.iter().find(|(_, at, _)| *at as usize == index) else {
            run.push(line);
            continue;
        };
        flush(&mut run, &mut parts);
        if show_diffs && let Some(edit) = edits.iter().find(|edit| &edit.key == key) {
            parts.push(Part {
                kind: PartKind::Edit,
                text: String::new(),
                key: Some(key.clone()),
                edit: Some(edit.clone()),
                run: None,
            });
        } else if show_tools {
            parts.push(Part {
                kind: PartKind::Tool,
                text: line.trim().to_owned(),
                key: Some(key.clone()),
                edit: None,
                run: None,
            });
        }
    }
    flush(&mut run, &mut parts);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use vendetta_app_wire::EditStatus;

    fn edit(key: &str) -> LiveEdit {
        LiveEdit {
            key: key.into(),
            status: EditStatus::Applied,
            files: Vec::new(),
        }
    }

    #[test]
    fn marks_are_stripped_and_matched() {
        let mut responses = vec![format!(
            "Fixing it.\n\n⏺ Edit(a.rs){m}k1{m}\n\n⏺ Edit(b.rs){m}k2{m}",
            m = EDIT_MARK
        )];
        let marks = strip(&mut responses, 0);
        assert_eq!(responses[0], "Fixing it.\n\n⏺ Edit(a.rs)\n\n⏺ Edit(b.rs)");
        assert_eq!(marks, vec![(0, 2, "k1".into()), (0, 4, "k2".into())]);
        let (edits, lines) = shown(0, &marks, &[edit("k2")]);
        assert_eq!(edits.len(), 1);
        assert_eq!(lines, vec![4]);
        assert_eq!(
            without_lines(&responses[0], &lines),
            "Fixing it.\n\n⏺ Edit(a.rs)"
        );
    }
}
