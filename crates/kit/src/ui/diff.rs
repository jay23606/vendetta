//! The code-change elements of plugin pages (docs/dev/plugin-ui-diffs.md) as
//! both apps draw them, over JSON: a file's hunks numbered and paired side by
//! side, a file tree's rows, the owner's marks in words, what a gesture on a
//! line does to the place being marked, and a note as it is kept. The reading
//! itself is `crate::diffs`, which the chooser draws with too.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::diffs::{self, DiffLine, Draft, HunkStart, TreeRow};
use crate::page_marks::MAX_NOTE;

/// A line of a hunk as the apps draw it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Line {
    /// Its index in the node's `lines`, which a mark names.
    pub index: usize,
    pub op: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<u32>,
    /// Its label in its node's `mark` (`line N` when the plugin gives none);
    /// none when the node takes no marks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A hunk's lines, and its rows side by side: each the place among `lines`
/// of its old line (left) and its new one (right).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hunk {
    pub lines: Vec<Line>,
    pub split: Vec<[Option<usize>; 2]>,
}

/// A hunk side by side: context on both sides, each run of removals paired
/// with the additions after it; by place in `lines`.
pub fn split_rows(lines: &[DiffLine]) -> Vec<[Option<usize>; 2]> {
    let mut rows = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if lines[at].op == ' ' {
            rows.push([Some(at), Some(at)]);
            at += 1;
            continue;
        }
        let removed: Vec<usize> = (at..lines.len())
            .take_while(|&i| lines[i].op == '-')
            .collect();
        at += removed.len();
        let added: Vec<usize> = (at..lines.len())
            .take_while(|&i| lines[i].op == '+')
            .collect();
        at += added.len();
        for k in 0..removed.len().max(added.len()) {
            rows.push([removed.get(k).copied(), added.get(k).copied()]);
        }
    }
    rows
}

/// A file's hunks in order, each numbered from its own starts or on from
/// the one before (a part that continues it).
pub fn hunks(nodes: &[Value]) -> Vec<Hunk> {
    let mut from: Option<HunkStart> = None;
    nodes
        .iter()
        .map(|node| {
            let (lines, next) = diffs::hunk_lines(node, from);
            from = Some(next);
            let mark = diffs::mark_of(node);
            Hunk {
                split: split_rows(&lines),
                lines: lines
                    .into_iter()
                    .map(|line| Line {
                        index: line.index,
                        op: line.op.to_string(),
                        text: line.text,
                        old: line.old,
                        new: line.new,
                        label: mark
                            .as_ref()
                            .and_then(|mark| diffs::mark_where(mark, Some(line.index), None)),
                    })
                    .collect(),
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct File {
    pub path: String,
    pub status: String,
    pub add: u32,
    pub del: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
}

/// A file tree's row: a folder (its path so far, ending in `/`), or a file
/// (its path, and its place in `files`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub depth: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Tree {
    pub files: Vec<File>,
    pub rows: Vec<Row>,
}

/// A `file_tree`'s entries (its parts' after its own) as files and rows.
pub fn tree(entries: &Value) -> Tree {
    let files = diffs::tree_files(entries);
    let mut folders: Vec<String> = Vec::new();
    let rows = diffs::tree_rows(&files)
        .into_iter()
        .map(|row| match row {
            TreeRow::Folder { name, depth } => {
                folders.truncate(depth);
                let key = format!("{}{name}/", folders.last().map_or("", String::as_str));
                folders.push(key.clone());
                Row {
                    key,
                    name,
                    depth,
                    file: None,
                }
            }
            TreeRow::File { name, depth, index } => Row {
                key: files[index].path.clone(),
                name,
                depth,
                file: Some(index),
            },
        })
        .collect();
    Tree {
        files: files
            .into_iter()
            .map(|file| File {
                path: file.path,
                status: file.status,
                add: file.add,
                del: file.del,
                node: file.node,
            })
            .collect(),
        rows,
    }
}

/// The place being marked: a node, a line or range of its lines (none: the
/// node itself), and the draft it is, when it is one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// A draft as the pick reads it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Held {
    pub id: String,
    pub node: String,
    #[serde(default)]
    pub line: Option<usize>,
}

/// What the owner did on a line: `tap` (a phone: a second tap in the same
/// node makes a range, the same line again picks nothing), `press` (a
/// pointer going down: the line alone, a drag may follow), `extend` (shift:
/// the range from the line picked), or `drag` from the line pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Gesture {
    Tap,
    Press,
    Extend,
    Drag,
}

/// What a gesture does: a place to mark, a draft to edit, or nothing picked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Picked {
    Place(Place),
    Edit(String),
    Clear,
}

/// A gesture on line `line` of `node`, with the place being marked and the
/// drafts held; `from` is where a drag began.
pub fn pick(
    editing: Option<&Place>,
    drafts: &[Held],
    node: &str,
    line: usize,
    gesture: Gesture,
    from: Option<usize>,
) -> Picked {
    let range = |first: usize| {
        let (line, end_line) = diffs::mark_range(first, line);
        Picked::Place(Place {
            node: node.to_owned(),
            line: Some(line),
            end_line,
            id: None,
        })
    };
    // A new place being marked in this node, from its first line.
    let started = editing
        .filter(|place| place.id.is_none() && place.node == node)
        .and_then(|place| {
            Some((
                place.line?,
                place.end_line.unwrap_or(place.line?),
                place.end_line,
            ))
        });
    match gesture {
        Gesture::Drag => return range(from.unwrap_or(line)),
        Gesture::Extend => {
            if let Some((first, _, _)) = started {
                return range(first);
            }
        }
        Gesture::Tap => {
            if let Some((first, last, end)) = started {
                if last == line && end.is_none() {
                    return Picked::Clear;
                }
                return range(first);
            }
        }
        Gesture::Press => {}
    }
    if gesture != Gesture::Extend
        && let Some(draft) = drafts
            .iter()
            .find(|draft| draft.node == node && draft.line == Some(line))
    {
        return Picked::Edit(draft.id.clone());
    }
    Picked::Place(Place {
        node: node.to_owned(),
        line: Some(line),
        end_line: None,
        id: None,
    })
}

/// A note as a mark keeps it: trimmed, at most [`MAX_NOTE`] characters;
/// nothing when it is empty.
pub fn note(text: &str) -> Option<String> {
    let kept: String = text.trim().chars().take(MAX_NOTE).collect();
    (!kept.is_empty()).then_some(kept)
}

/// A draft's place in words: its file's path (else its node's item, else
/// the node), then its lines, else "Whole file".
pub fn place_words(
    node: &Value,
    key: &str,
    file: &Value,
    line: Option<usize>,
    end: Option<usize>,
) -> String {
    let mark = diffs::mark_of(node);
    let head = file["path"]
        .as_str()
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .or_else(|| mark.as_ref().map(|mark| mark.item.clone()))
        .unwrap_or_else(|| key.to_owned());
    let lines = mark
        .as_ref()
        .and_then(|mark| diffs::mark_where(mark, line, end))
        .unwrap_or_else(|| "Whole file".to_owned());
    format!("{head} · {lines}")
}

/// The plugin page a `vendetta://page/PLUGIN/PAGE` link names: two
/// non-empty parts, no query or fragment, each percent-decoded.
pub fn page_link(href: &str) -> Option<(String, String)> {
    let href = href.trim();
    let scheme = href.get(..15)?;
    if !scheme.eq_ignore_ascii_case("vendetta://page") {
        return None;
    }
    let rest = href[15..].strip_prefix('/')?;
    let (plugin, page) = rest.split_once('/')?;
    let bad = |part: &str| {
        part.is_empty() || part.contains(['/', '?', '#']) || part.chars().any(char::is_whitespace)
    };
    if bad(plugin) || bad(page) {
        return None;
    }
    Some((decode(plugin)?, decode(page)?))
}

fn decode(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = part.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

/// [`hunks`] of a file's `diff_hunk` nodes, in order.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_hunks"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiHunks))]
pub fn hunks_json(nodes: &str) -> String {
    let nodes: Vec<Value> = serde_json::from_str(nodes).unwrap_or_default();
    json(&hunks(&nodes))
}

/// [`tree`] of a file tree's entries.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_file_tree"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiFileTree))]
pub fn tree_json(entries: &str) -> String {
    json(&tree(&serde_json::from_str(entries).unwrap_or(Value::Null)))
}

/// [`pick`] over JSON: the place being marked (or `null`), the drafts held,
/// and the gesture's name; `{place}`, `{edit: ID}`, or `"clear"`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_mark_pick"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiMarkPick))]
pub fn pick_json(
    editing: &str,
    drafts: &str,
    node: &str,
    line: u32,
    gesture: &str,
    from: Option<u32>,
) -> String {
    let editing: Option<Place> = serde_json::from_str(editing).unwrap_or_default();
    let drafts: Vec<Held> = serde_json::from_str(drafts).unwrap_or_default();
    let gesture: Gesture = serde_json::from_value(Value::from(gesture)).unwrap_or(Gesture::Press);
    json(&pick(
        editing.as_ref(),
        &drafts,
        node,
        line as usize,
        gesture,
        from.map(|from| from as usize),
    ))
}

/// [`note`]: the note kept, or nothing.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_mark_note"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiMarkNote))]
pub fn note_json(text: &str) -> Option<String> {
    note(text)
}

/// Where a mark is in its node's labels: `new 42`, `new 42 to new 44`;
/// nothing for the node itself or a node without `mark`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_mark_where"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiMarkWhere))]
pub fn where_json(node: &str, line: Option<u32>, end_line: Option<u32>) -> Option<String> {
    let node: Value = serde_json::from_str(node).ok()?;
    let mark = diffs::mark_of(&node)?;
    diffs::mark_where(
        &mark,
        line.map(|l| l as usize),
        end_line.map(|l| l as usize),
    )
}

/// [`place_words`] of a draft: its node, the node's key, and its file node (or `null`).
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_mark_place"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiMarkPlace))]
pub fn place_json(
    node: &str,
    key: &str,
    file: &str,
    line: Option<u32>,
    end_line: Option<u32>,
) -> String {
    let node: Value = serde_json::from_str(node).unwrap_or(Value::Null);
    let file: Value = serde_json::from_str(file).unwrap_or(Value::Null);
    place_words(
        &node,
        key,
        &file,
        line.map(|l| l as usize),
        end_line.map(|l| l as usize),
    )
}

/// Why these drafts can't go yet, else nothing: the server's limits.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_marks_problem"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiMarksProblem))]
pub fn problem_json(drafts: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Kept {
        node: String,
        #[serde(default)]
        note: String,
    }
    let drafts: Vec<Kept> = serde_json::from_str(drafts).unwrap_or_default();
    let drafts: Vec<Draft> = drafts
        .into_iter()
        .map(|kept| Draft {
            node: kept.node,
            line: None,
            end_line: None,
            note: kept.note,
        })
        .collect();
    diffs::drafts_problem(&drafts)
}

/// [`page_link`]: `{plugin, page}`, or `null`.
#[cfg_attr(feature = "ffi", uniffi::export(name = "ui_page_link"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = uiPageLink))]
pub fn page_link_json(href: &str) -> String {
    json(&page_link(href).map(|(plugin, page)| serde_json::json!({"plugin": plugin, "page": page})))
}

/// The JSON readers by name, as `fixtures/kit/ui_diff.json` names them.
pub fn by_name(name: &str, input: &Value) -> Option<Value> {
    let text = |key: &str| input[key].as_str().unwrap_or("").to_owned();
    let number = |key: &str| input[key].as_u64().map(|n| n as u32);
    let out = match name {
        "hunks" => serde_json::to_value(hunks(input.as_array()?)),
        "tree" => serde_json::to_value(tree(input)),
        "pick" => {
            let editing: Option<Place> = serde_json::from_value(input["editing"].clone()).ok();
            let drafts: Vec<Held> =
                serde_json::from_value(input["drafts"].clone()).unwrap_or_default();
            let gesture: Gesture = serde_json::from_value(input["gesture"].clone()).ok()?;
            serde_json::to_value(pick(
                editing.as_ref(),
                &drafts,
                &text("node"),
                number("line")? as usize,
                gesture,
                number("from").map(|f| f as usize),
            ))
        }
        "note" => serde_json::to_value(note(input.as_str()?)),
        "place" => serde_json::to_value(place_words(
            &input["node"],
            &text("key"),
            &input["file"],
            number("line").map(|l| l as usize),
            number("end_line").map(|l| l as usize),
        )),
        "problem" => serde_json::to_value(problem_json(&input.to_string())),
        "page_link" => serde_json::to_value(page_link(input.as_str()?)),
        _ => return None,
    };
    out.ok()
}
