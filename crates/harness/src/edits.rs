//! A tool call's code change as a bounded diff: what a harness's edit tools
//! say they change ([`FileChange`]), and the lines a chat shows of it.
//! In memory only, like all tool input.

use serde_json::Value;
use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};
use vendetta_protocol::relayed::{EditFile, EditStatus, LiveEdit};

/// The most lines and bytes of one file's diff.
pub const MAX_LINES: usize = 40;
pub const MAX_BYTES: usize = 4096;
/// The most files of one call.
pub const MAX_FILES: usize = 6;
/// A line is cut here.
const MAX_LINE_CHARS: usize = 200;
/// Past this much input, a diff is not worked out: the file is summarized.
const MAX_DIFFED_BYTES: usize = 256 * 1024;

/// What one edit tool call does to one file, as its input says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileChange {
    /// `old` is replaced by `new` somewhere in the file.
    Replace {
        path: String,
        old: String,
        new: String,
    },
    /// The file now holds `content`.
    Write { path: String, content: String },
    /// Hunks a patch tool states: lines as `EditFile::lines`.
    Patch {
        path: String,
        lines: Vec<String>,
        new_file: bool,
    },
}

/// One tool call that edits files, in a record of a transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditCall {
    /// Its place among the record's `Plugin::calls`.
    pub index: usize,
    /// The call's ID, where `calls` has none.
    pub id: Option<String>,
    pub files: Vec<FileChange>,
    /// The harness says when the call is answered; else it shows applied at once.
    pub confirmed: bool,
}

/// The key a call's edit goes by on the wire: letters and digits.
pub fn key_of(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let hex: String = digest[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("k{hex}")
}

/// The wire edit of a call, pending or as applied at once.
pub fn live_edit(key: String, call: &EditCall) -> Option<LiveEdit> {
    let mut files: Vec<EditFile> = Vec::new();
    let mut left_out = false;
    for found in call.files.iter().filter_map(file) {
        // Several changes to one file (a MultiEdit) are one card.
        match files.iter().position(|held| held.path == found.path) {
            Some(at) => join(&mut files[at], found),
            None if files.len() < MAX_FILES => files.push(found),
            None => left_out = true,
        }
    }
    if left_out && let Some(last) = files.last_mut() {
        last.truncated = true;
    }
    (!files.is_empty()).then_some(LiveEdit {
        key,
        status: if call.confirmed {
            EditStatus::Pending
        } else {
            EditStatus::Applied
        },
        files,
    })
}

/// `more` after `held`, within the caps; `truncated` when some was left out.
fn join(held: &mut EditFile, more: EditFile) {
    held.added = held.added.saturating_add(more.added);
    held.removed = held.removed.saturating_add(more.removed);
    held.truncated |= more.truncated;
    let mut bytes: usize = held.lines.iter().map(String::len).sum();
    for line in more.lines {
        if held.lines.len() >= MAX_LINES || bytes + line.len() > MAX_BYTES {
            held.truncated = true;
            break;
        }
        bytes += line.len();
        held.lines.push(line);
    }
}

/// A path a client can show: no control characters, at most 1,024 bytes; none left, none shown.
fn clean_path(path: &str) -> Option<String> {
    let clean: String = path.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    let mut end = clean.len().min(1024);
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    (end > 0).then(|| clean[..end].to_owned())
}

fn file(change: &FileChange) -> Option<EditFile> {
    let mut file = file_of(change)?;
    file.path = clean_path(&file.path)?;
    Some(file)
}

fn file_of(change: &FileChange) -> Option<EditFile> {
    match change {
        FileChange::Replace { path, old, new } => {
            Some(replaced(path, old, new)).filter(|file| file.added + file.removed > 0)
        }
        FileChange::Write { path, content } => Some(written(path, content)),
        FileChange::Patch {
            path,
            lines,
            new_file,
        } => Some(patched(path, lines, *new_file)),
    }
}

fn shown(line: &str) -> String {
    let line = line.trim_end_matches(['\n', '\r']);
    match line.char_indices().nth(MAX_LINE_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

/// Keeps lines to the caps; whether any were left out.
fn capped(all: Vec<String>) -> (Vec<String>, bool) {
    let mut lines = Vec::new();
    let mut bytes = 0;
    let mut cut = false;
    for line in all {
        if lines.len() >= MAX_LINES || bytes + line.len() > MAX_BYTES {
            cut = true;
            break;
        }
        bytes += line.len();
        lines.push(line);
    }
    (lines, cut)
}

fn count(text: &str) -> u32 {
    text.lines().count().try_into().unwrap_or(u32::MAX)
}

fn replaced(path: &str, old: &str, new: &str) -> EditFile {
    if old.len() + new.len() > MAX_DIFFED_BYTES {
        let mut lines: Vec<String> = old
            .lines()
            .take(10)
            .map(|l| format!("-{}", shown(l)))
            .collect();
        lines.extend(new.lines().take(10).map(|l| format!("+{}", shown(l))));
        let (lines, _) = capped(lines);
        return EditFile {
            path: path.into(),
            added: count(new),
            removed: count(old),
            new_file: false,
            truncated: true,
            lines,
        };
    }
    let diff = TextDiff::from_lines(old, new);
    let (mut added, mut removed) = (0u32, 0u32);
    let mut lines = Vec::new();
    for group in diff.grouped_ops(2) {
        lines.push("@".to_owned());
        for op in group {
            for change in diff.iter_changes(&op) {
                let (mark, count) = match change.tag() {
                    ChangeTag::Delete => ('-', &mut removed),
                    ChangeTag::Insert => ('+', &mut added),
                    ChangeTag::Equal => (' ', &mut 0),
                };
                *count += 1;
                lines.push(format!("{mark}{}", shown(change.value())));
            }
        }
    }
    let (lines, truncated) = capped(lines);
    EditFile {
        path: path.into(),
        added,
        removed,
        new_file: false,
        truncated,
        lines,
    }
}

fn written(path: &str, content: &str) -> EditFile {
    let all: Vec<String> = content
        .lines()
        .take(MAX_LINES + 1)
        .map(|line| format!("+{}", shown(line)))
        .collect();
    let (lines, cut) = capped(all);
    let total = count(content);
    EditFile {
        path: path.into(),
        added: total,
        removed: 0,
        new_file: true,
        truncated: cut || total as usize > lines.len(),
        lines,
    }
}

fn patched(path: &str, lines: &[String], new_file: bool) -> EditFile {
    let added = lines.iter().filter(|l| l.starts_with('+')).count();
    let removed = lines.iter().filter(|l| l.starts_with('-')).count();
    let all: Vec<String> = lines
        .iter()
        .map(|line| {
            let mut kept = shown(line);
            if kept.is_empty() {
                kept.push(' ');
            }
            kept
        })
        .collect();
    let (lines, truncated) = capped(all);
    EditFile {
        path: path.into(),
        added: added.try_into().unwrap_or(u32::MAX),
        removed: removed.try_into().unwrap_or(u32::MAX),
        new_file,
        truncated,
        lines,
    }
}

/// Codex's `apply_patch` text as its files' changes. `None` when `text`
/// holds no patch.
pub fn apply_patch(text: &str) -> Option<Vec<FileChange>> {
    let start = text.find("*** Begin Patch")?;
    let mut files: Vec<FileChange> = Vec::new();
    let mut current: Option<(String, Vec<String>, bool)> = None;
    let finish = |current: &mut Option<(String, Vec<String>, bool)>,
                  files: &mut Vec<FileChange>| {
        if let Some((path, lines, new_file)) = current.take() {
            files.push(FileChange::Patch {
                path,
                lines,
                new_file,
            });
        }
    };
    for line in text[start..].lines().skip(1) {
        if line.starts_with("*** End Patch") {
            break;
        }
        if let Some(path) = line.strip_prefix("*** Update File: ") {
            finish(&mut current, &mut files);
            current = Some((path.trim().to_owned(), Vec::new(), false));
        } else if let Some(path) = line.strip_prefix("*** Add File: ") {
            finish(&mut current, &mut files);
            current = Some((path.trim().to_owned(), Vec::new(), true));
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            finish(&mut current, &mut files);
            current = Some((
                path.trim().to_owned(),
                vec!["-(file deleted)".into()],
                false,
            ));
        } else if line.starts_with("*** ") {
            continue;
        } else if let Some((_, lines, _)) = current.as_mut() {
            if let Some(heading) = line.strip_prefix("@@") {
                lines.push(format!("@{}", heading.trim()));
            } else if matches!(line.chars().next(), Some('+' | '-' | ' ')) {
                lines.push(line.to_owned());
            }
        }
    }
    finish(&mut current, &mut files);
    (!files.is_empty()).then_some(files)
}

/// The string leaves of `value`, a call's input, which may itself be JSON text.
pub fn strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            if let Ok(inner @ (Value::Object(_) | Value::Array(_))) = serde_json::from_str(text) {
                strings(&inner, out);
            } else {
                out.push(text.clone());
            }
        }
        Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| strings(item, out)),
        _ => {}
    }
}

/// The first of `names` that `input` has as text.
pub fn text<'v>(input: &'v Value, names: &[&str]) -> Option<&'v str> {
    names.iter().find_map(|name| input[*name].as_str())
}

const PATHS: [&str; 6] = [
    "file_path",
    "path",
    "Path",
    "TargetFile",
    "target_file",
    "filePath",
];
const OLD: [&str; 6] = [
    "Target",
    "old_string",
    "old_text",
    "oldText",
    "TargetContent",
    "oldString",
];
const NEW: [&str; 6] = [
    "Replacement",
    "new_string",
    "new_text",
    "newText",
    "ReplacementContent",
    "newString",
];
const CONTENT: [&str; 4] = ["content", "Content", "CodeContent", "file_text"];
const CHUNKS: [&str; 4] = ["edits", "Edits", "ReplacementChunks", "replacements"];

fn replaces(path: &str, part: &Value, into: &mut Vec<FileChange>) {
    if let (Some(old), Some(new)) = (text(part, &OLD), text(part, &NEW)) {
        into.push(FileChange::Replace {
            path: path.into(),
            old: old.into(),
            new: new.into(),
        });
    }
}

const EDIT_TOOLS: [&str; 15] = [
    "apply_patch",
    "shell",
    "exec",
    "exec_command",
    "local_shell",
    "edit",
    "multiedit",
    "replace_file_content",
    "multi_replace_file_content",
    "edit_file",
    "str_replace",
    "write",
    "write_to_file",
    "create_file",
    "write_file",
];

/// What the tool `name` called with `input` changes in files, for the edit
/// tools of Claude Code, Codex, omp and Antigravity; none for any other.
pub fn from_input(name: &str, input: &Value) -> Vec<FileChange> {
    let name = name.to_ascii_lowercase();
    // Most calls (reads, searches, commands) change no file: no copy of their input.
    if !EDIT_TOOLS.contains(&name.as_str()) {
        return Vec::new();
    }
    let input = match input {
        Value::String(raw) => serde_json::from_str(raw).unwrap_or_else(|_| input.clone()),
        other => other.clone(),
    };
    let mut changes = Vec::new();
    match name.as_str() {
        "apply_patch" | "shell" | "exec" | "exec_command" | "local_shell" => {
            let mut leaves = Vec::new();
            strings(&input, &mut leaves);
            if let Some(files) = leaves.iter().find_map(|leaf| apply_patch(leaf)) {
                changes = files;
            }
        }
        "edit"
        | "multiedit"
        | "replace_file_content"
        | "multi_replace_file_content"
        | "edit_file"
        | "str_replace" => {
            let Some(path) = text(&input, &PATHS) else {
                return changes;
            };
            replaces(path, &input, &mut changes);
            for key in CHUNKS {
                for part in input[key].as_array().into_iter().flatten() {
                    replaces(path, part, &mut changes);
                }
            }
        }
        "write" | "write_to_file" | "create_file" | "write_file" => {
            if let (Some(path), Some(content)) = (text(&input, &PATHS), text(&input, &CONTENT)) {
                changes.push(FileChange::Write {
                    path: path.into(),
                    content: content.into(),
                });
            }
        }
        _ => {}
    }
    changes
}

/// The edit calls among a record's tool calls `(id, name, input)` in order:
/// each with `id` as `ids` gives it (else the call's own, which a harness that
/// never answers its calls has none of).
pub fn edit_calls<'v>(
    calls: impl IntoIterator<Item = (Option<&'v str>, &'v str, &'v Value)>,
    mut ids: impl FnMut(usize) -> Option<String>,
) -> Vec<EditCall> {
    calls
        .into_iter()
        .enumerate()
        .filter_map(|(index, (id, name, input))| {
            let files = from_input(name, input);
            (!files.is_empty()).then(|| EditCall {
                index,
                confirmed: id.is_some(),
                id: id.map(str::to_owned).or_else(|| ids(index)),
                files,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replacement_shows_its_hunk() {
        let file = replaced(
            "a.rs",
            "let a = 1;\nlet b = 2;\n",
            "let a = 1;\nlet b = 3;\n",
        );
        assert_eq!((file.added, file.removed), (1, 1));
        assert_eq!(
            file.lines,
            vec!["@", " let a = 1;", "-let b = 2;", "+let b = 3;"]
        );
        assert!(!file.truncated);
    }

    #[test]
    fn a_big_write_shows_its_start() {
        let content: String = (0..500).map(|i| format!("line {i}\n")).collect();
        let file = written("new.rs", &content);
        assert!(file.new_file && file.truncated);
        assert_eq!(file.added, 500);
        assert_eq!(file.lines.len(), MAX_LINES);
    }

    #[test]
    fn bytes_are_capped_too() {
        let content = "x".repeat(190) + "\n";
        let file = written("w", &content.repeat(100));
        assert!(file.lines.iter().map(String::len).sum::<usize>() <= MAX_BYTES);
        assert!(file.truncated);
    }

    #[test]
    fn a_patch_reads_as_files() {
        let text = "*** Begin Patch\n*** Update File: src/a.rs\n@@ fn main\n ctx\n-old\n+new\n*** Add File: b.txt\n+hi\n*** End Patch\n";
        let files = apply_patch(text).unwrap();
        assert_eq!(files.len(), 2);
        let first = file(&files[0]).unwrap();
        assert_eq!(first.lines, vec!["@fn main", " ctx", "-old", "+new"]);
        assert_eq!((first.added, first.removed), (1, 1));
        assert!(file(&files[1]).unwrap().new_file);
        assert!(apply_patch("ls").is_none());
    }

    #[test]
    fn each_harness_edit_tool_reads() {
        use serde_json::json;
        let claude = from_input(
            "Edit",
            &json!({"file_path": "a", "old_string": "x", "new_string": "y"}),
        );
        assert_eq!(claude.len(), 1);
        let multi = from_input(
            "MultiEdit",
            &json!({"file_path": "a", "edits": [{"old_string": "1", "new_string": "2"}, {"old_string": "3", "new_string": "4"}]}),
        );
        assert_eq!(multi.len(), 2);
        assert_eq!(
            from_input("Write", &json!({"file_path": "a", "content": "c"})).len(),
            1
        );
        let codex = from_input(
            "apply_patch",
            &json!("{\"input\": \"*** Begin Patch\\n*** Add File: a\\n+x\\n*** End Patch\"}"),
        );
        assert_eq!(codex.len(), 1);
        let agy = from_input(
            "replace_file_content",
            &json!({"TargetFile": "a", "TargetContent": "x", "ReplacementContent": "y"}),
        );
        assert_eq!(agy.len(), 1);
        assert!(from_input("Bash", &json!({"command": "ls"})).is_empty());
    }

    #[test]
    fn antigravity_cli_edit_and_write_tools_read() {
        use serde_json::json;
        let one = from_input(
            "edit_file",
            &json!({"Path": "a.rs", "Target": "x", "Replacement": "y"}),
        );
        assert_eq!(one.len(), 1);
        let many = from_input(
            "edit_file",
            &json!({"Path": "a.rs", "Edits": [
                {"Target": "1", "Replacement": "2"}, {"Target": "3", "Replacement": "4"}]}),
        );
        assert_eq!(many.len(), 2);
        // Values are the call's own: text that looks like JSON stays text.
        let literal = from_input(
            "edit_file",
            &json!({"Path": "a.rs", "Target": "\"foo\"", "Replacement": "[1, 3]"}),
        );
        assert!(
            matches!(&literal[..], [FileChange::Replace { old, new, .. }] if old == "\"foo\"" && new == "[1, 3]")
        );
        let written = from_input(
            "write_file",
            &json!({"Path": "b.rs", "Content": "hi", "Overwrite": true}),
        );
        assert!(
            matches!(&written[..], [FileChange::Write { path, content }] if path == "b.rs" && content == "hi")
        );
    }

    #[test]
    fn changes_to_one_file_are_one_card_and_more_files_than_fit_say_so() {
        let replace = |path: &str, old: &str| FileChange::Replace {
            path: path.into(),
            old: old.into(),
            new: format!("{old}!"),
        };
        let call = |files| EditCall {
            index: 0,
            id: Some("c".into()),
            files,
            confirmed: true,
        };
        let multi = live_edit(
            "k".into(),
            &call((0..8).map(|n| replace("a.rs", &format!("{n}"))).collect()),
        )
        .unwrap();
        assert_eq!(multi.files.len(), 1);
        assert_eq!((multi.files[0].added, multi.files[0].removed), (8, 8));
        assert!(multi.files[0].lines.len() <= MAX_LINES);
        let many = live_edit(
            "k".into(),
            &call((0..8).map(|n| replace(&format!("{n}.rs"), "x")).collect()),
        )
        .unwrap();
        assert_eq!(many.files.len(), MAX_FILES);
        assert!(many.files.last().unwrap().truncated);
    }

    #[test]
    fn text_that_looks_like_json_is_not_decoded_for_any_harness() {
        use serde_json::json;
        let quoted = from_input(
            "Edit",
            &json!({"file_path": "a", "old_string": "\"foo\"", "new_string": "\"bar\""}),
        );
        assert!(
            matches!(&quoted[..], [FileChange::Replace { old, new, .. }] if old == "\"foo\"" && new == "\"bar\"")
        );
        let array = from_input(
            "Edit",
            &json!({"file_path": "a", "old_string": "[1, 2]", "new_string": "[1, 3]"}),
        );
        assert!(
            matches!(&array[..], [FileChange::Replace { old, new, .. }] if old == "[1, 2]" && new == "[1, 3]")
        );
        let write = from_input(
            "Write",
            &json!({"file_path": "a.json", "content": "[1, 2]"}),
        );
        assert!(matches!(&write[..], [FileChange::Write { content, .. }] if content == "[1, 2]"));
    }

    #[test]
    fn a_path_a_client_cannot_show_is_cleaned_or_the_file_dropped() {
        assert_eq!(clean_path("a\n/b\t.rs").as_deref(), Some("a/b.rs"));
        assert_eq!(clean_path(" \n "), None);
        assert_eq!(clean_path(""), None);
        assert_eq!(clean_path(&"é".repeat(2000)).unwrap().len(), 1024);
        let write = FileChange::Write {
            path: "\n".into(),
            content: "x".into(),
        };
        assert!(file(&write).is_none());
    }

    #[test]
    fn keys_are_letters_and_digits() {
        assert!(
            key_of("toolu_01/x")
                .chars()
                .all(|c| c.is_ascii_alphanumeric())
        );
    }
}
