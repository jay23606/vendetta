//! Diff document rendering: file trees, collapsible files, hunks, and review threads.

use super::tree::{TreeRow, tree_rows};
use super::{ADD_BG, DEL_BG, OPEN_FILE, Row, focusable, padded, plain, wrap};
use crate::dialog::{BLUE, FG, GREEN, MUTED, RED, SURFACE, YELLOW};
use crate::plugin_page::{Look, View, on, strings, text};
use ratatui::prelude::*;
use serde_json::Value;
use std::collections::HashMap;
use vendetta_kit::diffs::{self, HunkStart};

/// Line continuity and anchored review threads passed into [`View::hunk_rows`].
pub(super) struct HunkContext<'a> {
    pub from: Option<HunkStart>,
    pub threads: &'a HashMap<usize, Vec<String>>,
}

fn status_letter(status: &str) -> (&'static str, Color) {
    match status {
        "added" => ("A", GREEN),
        "deleted" => ("D", RED),
        "renamed" => ("R", BLUE),
        "binary" => ("B", MUTED),
        "staged" => ("S", GREEN),
        "unstaged" => ("U", YELLOW),
        "untracked" => ("?", MUTED),
        _ => ("M", YELLOW),
    }
}

fn reason_word(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "lockfile" => "Lockfile",
        "generated" => "Generated",
        "large" => "Large",
        "binary" => "Binary",
        _ => return None,
    })
}

/// Code as one row shows it: tabs as four spaces, control characters as `?`.
fn code(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\t' => shown.push_str("    "),
            character if character.is_control() => shown.push('?'),
            character => shown.push(character),
        }
    }
    shown
}

impl View {
    /// A file tree's entries, with those of its parts.
    pub(crate) fn tree_entries(&self, node: &Value) -> Vec<diffs::TreeFile> {
        let mut files = diffs::tree_files(&node["entries"]);
        for part in strings(&node["parts"]) {
            if let Some(part) = self.page.nodes.get(part) {
                files.extend(diffs::tree_files(&part["entries"]));
            }
        }
        files
    }

    pub(super) fn tree_rows(&self, key: &str, node: &Value, width: u16, out: &mut Vec<Row>) {
        let files = self.tree_entries(node);
        for row in tree_rows(&files) {
            match row {
                TreeRow::Folder { name, depth } => out.push(plain(
                    format!("{}▾ {name}/", "  ".repeat(depth + 1)),
                    Style::default().fg(MUTED),
                )),
                TreeRow::File { name, depth, index } => {
                    let file = &files[index];
                    let (letter, color) = status_letter(&file.status);
                    let line = Line::from(vec![
                        Span::raw("  ".repeat(depth + 1)),
                        Span::styled(format!("{letter} "), Style::default().fg(color)),
                        Span::styled(name, Style::default().fg(FG)),
                        Span::styled(format!("  +{}", file.add), Style::default().fg(GREEN)),
                        Span::styled(format!(" −{}", file.del), Style::default().fg(RED)),
                    ]);
                    out.push(if file.node.is_some() {
                        focusable(line, key, Some(index), width)
                    } else {
                        Row {
                            line,
                            ..Row::default()
                        }
                    });
                }
            }
        }
        out.push(Row::default());
    }

    /// The drafts' numbers, 1 on.
    fn draft_numbers<'a>(&'a self, node: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
        self.drafts
            .iter()
            .enumerate()
            .filter(move |(_, draft)| draft.node == node)
            .map(|(index, draft)| (index + 1, draft.line.unwrap_or(usize::MAX)))
    }

    pub(super) fn file_rows(
        &self,
        key: &str,
        node: &Value,
        width: u16,
        look: &Look,
        out: &mut Vec<Row>,
    ) {
        let open = self.file_open(key, node);
        let header = out.len();
        let (letter, color) = status_letter(text(&node["status"]));
        let mut spans = vec![
            Span::styled(if open { " ▾ " } else { " ▸ " }, Style::default().fg(MUTED)),
            Span::styled(format!("{letter} "), Style::default().fg(color)),
        ];
        let old = text(&node["old_path"]);
        if !old.is_empty() {
            spans.push(Span::styled(
                format!("{} → ", code(old)),
                Style::default().fg(MUTED),
            ));
        }
        spans.push(Span::styled(
            code(text(&node["path"])),
            Style::default().fg(FG),
        ));
        for (number, line) in self.draft_numbers(key) {
            if line == usize::MAX {
                spans.push(Span::styled(
                    format!(" {number}"),
                    Style::default().fg(YELLOW),
                ));
            }
        }
        if let Some(reason) = reason_word(text(&node["reason"])) {
            spans.push(Span::styled(
                format!("  {reason}"),
                Style::default().fg(MUTED),
            ));
        }
        spans.push(Span::styled(
            format!("  +{}", node["add"].as_u64().unwrap_or(0)),
            Style::default().fg(GREEN),
        ));
        spans.push(Span::styled(
            format!(" −{}", node["del"].as_u64().unwrap_or(0)),
            Style::default().fg(RED),
        ));
        let background = Style::default().bg(SURFACE);
        let line = padded(Line::from(spans), width, background).style(background);
        out.push(focusable(line, key, None, width));
        let children = self.children(node, "children", look);
        let hunks: Vec<&String> = children
            .iter()
            .filter(|child| self.page.nodes[*child]["kind"] == "diff_hunk")
            .collect();
        // Threads under their lines, by hunk and line; the rest under the header.
        let mut placed: HashMap<String, HashMap<usize, Vec<String>>> = HashMap::new();
        let mut loose = Vec::new();
        for thread in children
            .iter()
            .filter(|child| self.page.nodes[*child]["kind"] == "thread")
        {
            let anchor = &self.page.nodes[thread]["anchor"];
            let target = text(&anchor["node"]);
            match anchor["line"].as_u64() {
                Some(line) if hunks.iter().any(|hunk| *hunk == target) => placed
                    .entry(target.to_owned())
                    .or_default()
                    .entry(line as usize)
                    .or_default()
                    .push(thread.clone()),
                _ => loose.push(thread.clone()),
            }
        }
        let start = out.len();
        for thread in &loose {
            self.thread_rows(&self.page.nodes[thread], width, 4, look, out);
        }
        if open {
            let mut from: Option<HunkStart> = None;
            for hunk in &hunks {
                let node = &self.page.nodes[*hunk];
                let threads = placed.remove(*hunk).unwrap_or_default();
                from = Some(self.hunk_rows(
                    hunk,
                    node,
                    width,
                    HunkContext {
                        from,
                        threads: &threads,
                    },
                    look,
                    out,
                ));
            }
            if hunks.is_empty() {
                let words = if node["lazy"] == true {
                    if self.loading.contains(key) {
                        "Loading…"
                    } else {
                        "Its lines load when you open it."
                    }
                } else if node["status"] == "binary" {
                    "Binary file: no lines to show."
                } else {
                    "No lines to show here."
                };
                out.push(plain(format!("    {words}"), Style::default().fg(MUTED)));
            }
            if on(&node["on"]).is_some() {
                out.push(focusable(
                    Line::styled("    Open the whole file", Style::default().fg(BLUE)),
                    key,
                    Some(OPEN_FILE),
                    width,
                ));
            }
        }
        for row in &mut out[start..] {
            row.file = Some(header);
        }
        out.push(Row::default());
    }

    /// A hunk's header, then its lines, each with its numbers, what marks
    /// it, its sign, and its code; threads under their lines. Where the
    /// next part's numbers go on from.
    pub(super) fn hunk_rows(
        &self,
        key: &str,
        node: &Value,
        width: u16,
        context: HunkContext<'_>,
        look: &Look,
        out: &mut Vec<Row>,
    ) -> HunkStart {
        let HunkContext { from, threads } = context;
        let continued = text(&node["header"]).is_empty() && from.is_some();
        let (lines, next) = diffs::hunk_lines(node, from);
        let header = text(&node["header"]);
        if !header.is_empty() {
            out.push(plain(
                format!("    {}", code(header)),
                Style::default().fg(BLUE),
            ));
        } else if !continued && lines.is_empty() {
            return next;
        }
        let digits = lines
            .iter()
            .flat_map(|line| [line.old, line.new])
            .flatten()
            .max()
            .unwrap_or(1)
            .to_string()
            .len()
            .max(3);
        let starts: HashMap<usize, usize> = self
            .drafts
            .iter()
            .enumerate()
            .filter(|(_, draft)| draft.node == key)
            .filter_map(|(index, draft)| Some((draft.line?, index + 1)))
            .collect();
        for line in &lines {
            let number = |value: Option<u32>| {
                value.map_or_else(|| " ".repeat(digits), |value| format!("{value:>digits$}"))
            };
            let (sign, color, background) = match line.op {
                '+' => ("+", GREEN, Some(ADD_BG)),
                '-' => ("−", RED, Some(DEL_BG)),
                _ => (" ", FG, None),
            };
            let row_style = background.map_or(Style::default(), |bg| Style::default().bg(bg));
            let marker = match starts.get(&line.index) {
                Some(number) => Span::styled(format!("{number:>2}"), Style::default().fg(YELLOW)),
                None if self
                    .drafts
                    .iter()
                    .any(|draft| draft.covers(key, line.index)) =>
                {
                    Span::styled(" ┃", Style::default().fg(YELLOW))
                }
                None => Span::raw("  "),
            };
            let spans = vec![
                marker,
                Span::styled(
                    format!("{} {} ", number(line.old), number(line.new)),
                    Style::default().fg(MUTED),
                ),
                Span::styled(format!("{sign} "), Style::default().fg(color)),
                Span::styled(code(&line.text), Style::default().fg(color)),
            ];
            let row = padded(Line::from(spans), width, row_style).style(row_style);
            out.push(focusable(row, key, Some(line.index), width));
            for thread in threads.get(&line.index).into_iter().flatten() {
                self.thread_rows(&self.page.nodes[thread], width, digits * 2 + 6, look, out);
            }
        }
        next
    }

    /// A thread under its line: its number and state, then each reply.
    pub(super) fn thread_rows(
        &self,
        node: &Value,
        width: u16,
        indent: usize,
        look: &Look,
        out: &mut Vec<Row>,
    ) {
        let state = match text(&node["state"]) {
            "" => "open",
            state => state,
        };
        let color = match state {
            "addressed" => GREEN,
            "outdated" => MUTED,
            _ => YELLOW,
        };
        let bar = || {
            Span::styled(
                format!("{}┃ ", " ".repeat(indent)),
                Style::default().fg(color),
            )
        };
        let mut head = vec![bar()];
        if let Some(number) = node["number"].as_u64() {
            head.push(Span::styled(
                format!(" {number} "),
                Style::default().fg(color),
            ));
            head.push(Span::raw(" "));
        }
        match state {
            "addressed" => head.push(Span::styled("Addressed ", Style::default().fg(GREEN))),
            "outdated" => head.push(Span::styled("Outdated ", Style::default().fg(MUTED))),
            _ => {}
        }
        head.push(Span::styled(
            text(&node["kicker"]).to_owned(),
            Style::default().fg(MUTED),
        ));
        out.push(Row {
            line: Line::from(head),
            ..Row::default()
        });
        let room = usize::from(width).saturating_sub(indent + 2);
        let words = if state == "outdated" { MUTED } else { FG };
        for item in node["items"].as_array().into_iter().flatten() {
            let Some(said) = item["text"].as_str() else {
                continue;
            };
            let who = if item["who"] == "agent" {
                "Agent"
            } else {
                "You"
            };
            let age = super::super::ago(item["time"].as_i64().unwrap_or_default(), look.now);
            let mut line = vec![bar(), Span::styled(who, Style::default().fg(BLUE))];
            if !age.is_empty() {
                line.push(Span::styled(
                    format!(" · {age}"),
                    Style::default().fg(MUTED),
                ));
            }
            out.push(Row {
                line: Line::from(line),
                ..Row::default()
            });
            for text in wrap(said, room) {
                out.push(Row {
                    line: Line::from(vec![bar(), Span::styled(text, Style::default().fg(words))]),
                    ..Row::default()
                });
            }
        }
    }
}
