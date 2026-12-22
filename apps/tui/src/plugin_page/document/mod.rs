//! A page without lanes, drawn as a document: its nodes flattened to rows
//! that scroll, the focus moving from row to row and, in a diff, from line to
//! line. Code changes draw here (docs/dev/plugin-ui-diffs.md): a file tree, files
//! that fold, hunks unified with their numbers, threads under their lines, and
//! the owner's mark drafts beside the lines they mark. Any other node draws as
//! it would on a page with lanes, and its rows join the document.

mod diffs;
mod nav;
mod sections;
mod tree;

use super::{Look, View, figures, render, strings, text, tone};
use crate::dialog::{self, BLUE, FG, MUTED, SURFACE, YELLOW};
use diffs::HunkContext;
use ratatui::{prelude::*, widgets::Paragraph};
use serde_json::Value;
use std::{collections::HashMap, rc::Rc};

/// A file's item for its "Open the whole file" row.
pub(crate) const OPEN_FILE: usize = usize::MAX;
pub(crate) use crate::dialog::{ADD_BG, DEL_BG, PICKED_BG};
/// The most rows one node draws as, so no page grows without bound.
const MOST_ROWS: usize = 200_000;
/// Between a heading's title, subtitle, and meters, and a grid's cells.
const GAP: usize = 3;

/// A place that takes the focus in a document: a node, and for some an
/// item within it (a hunk's line, a tree's file, a control's option).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub key: String,
    pub item: Option<usize>,
    pub x: u16,
    pub width: u16,
    pub height: u16,
}

/// One row of a document.
#[derive(Clone, Debug, Default)]
pub(crate) struct Row {
    pub line: Line<'static>,
    pub targets: Vec<Target>,
    /// In a file's body: the row of its header, which stays on top.
    pub file: Option<usize>,
}

/// The rows last built, and for what.
#[derive(Default)]
pub(crate) struct Built {
    key: Option<(u64, u16, bool, i64)>,
    pub rows: Rc<Vec<Row>>,
}

/// `text` in lines of at most `width` columns, broken between words.
pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let word = dialog::one_line(word).into_owned();
            let room = dialog::width(&line) + usize::from(!line.is_empty());
            if !line.is_empty() && room + dialog::width(&word) > width {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            let mut rest = word.as_str();
            while dialog::width(rest) > width {
                let head = dialog::head(rest, width);
                let taken = head.trim_end_matches('…').len().max(1);
                lines.push(rest[..taken].to_owned());
                rest = &rest[taken..];
            }
            line.push_str(rest);
        }
        lines.push(line);
    }
    lines
}

/// A row of plain text in one style.
fn plain(text: impl Into<String>, style: Style) -> Row {
    Row {
        line: Line::styled(text.into(), style),
        ..Row::default()
    }
}

/// A row that takes the focus across its width.
pub(in crate::plugin_page) fn focusable(
    line: Line<'static>,
    key: &str,
    item: Option<usize>,
    width: u16,
) -> Row {
    Row {
        line,
        targets: vec![Target {
            key: key.to_owned(),
            item,
            x: 0,
            width,
            height: 1,
        }],
        file: None,
    }
}

/// A line padded with spaces to `width` columns, so its background reaches
/// the edge.
fn padded(mut line: Line<'static>, width: u16, style: Style) -> Line<'static> {
    let used = line.width();
    if used < usize::from(width) {
        line.spans
            .push(Span::styled(" ".repeat(usize::from(width) - used), style));
    }
    line
}

impl View {
    /// Whether this page draws as a document: it has no lanes.
    pub(crate) fn is_document(&self, look: &Look) -> bool {
        self.lanes_key(look).is_none()
    }

    /// Whether a file shows its body here: as its `collapsed` says, until
    /// the owner folds or unfolds it.
    pub(crate) fn file_open(&self, key: &str, node: &Value) -> bool {
        self.opened
            .get(key)
            .copied()
            .unwrap_or(node["collapsed"] != true)
    }

    /// Whether the owner's drafts and the page's rows need building again.
    /// Whether a section folds: one published `collapsed`, open or not.
    pub(crate) fn folds(node: &Value) -> bool {
        node["kind"] == "section" && node["collapsed"].is_boolean()
    }

    /// Whether a section that folds shows its children: as its `collapsed`
    /// says, until opened or closed here.
    pub(crate) fn section_open(&self, key: &str, node: &Value) -> bool {
        self.opened
            .get(key)
            .copied()
            .unwrap_or(node["collapsed"] != true)
    }

    /// Opens or closes the focused section that folds; false when the focus
    /// is on none.
    pub(crate) fn toggle_section(&mut self) -> bool {
        let Some(key) = self.focus.clone() else {
            return false;
        };
        let Some(node) = self.page.nodes.get(&key).filter(|node| Self::folds(node)) else {
            return false;
        };
        let open = !self.section_open(&key, node);
        self.opened.insert(key, open);
        self.changed();
        true
    }

    pub(crate) fn changed(&mut self) {
        self.generation += 1;
    }

    fn rows(&self, width: u16, look: &Look) -> Rc<Vec<Row>> {
        let key = (
            self.generation,
            width,
            self.narrow.get(),
            look.now.timestamp() / 30,
        );
        if self.built.borrow().key == Some(key) {
            return self.built.borrow().rows.clone();
        }
        self.building.set(true);
        self.heading_end.set(None);
        self.section_depth.set(0);
        let mut rows = Vec::new();
        self.node_rows(&self.page.root.clone(), width, look, &mut rows, 0);
        self.building.set(false);
        let rows = Rc::new(rows);
        *self.built.borrow_mut() = Built {
            key: Some(key),
            rows: rows.clone(),
        };
        rows
    }

    fn node_rows(&self, key: &str, width: u16, look: &Look, out: &mut Vec<Row>, depth: usize) {
        if out.len() >= MOST_ROWS || depth > 32 {
            return;
        }
        let Some(node) = self.shown(key, look) else {
            return;
        };
        let kind = text(&node["kind"]);
        match kind {
            "stack" if node["style"] == "strip" => self.drawn_rows(key, width, look, out),
            // A picture beside what it shows: the terminal draws no picture, so
            // what it shows stands alone.
            "stack" if node["style"] == "media" => {
                for child in self.children(node, "children", look) {
                    self.node_rows(&child, width, look, out, depth + 1);
                }
            }
            "stack" if node["axis"] == "row" => self.row_of(node, width, look, out, depth),
            "grid" if self.figure_grid(node, look) => self.grid_rows(node, width, look, out),
            // Tiles are a list here: one under another, each with its text.
            "grid" => self.list_rows(node, width, look, out, depth),
            "stack" | "tab" | "sections" => {
                for child in self.children(node, "children", look) {
                    self.node_rows(&child, width, look, out, depth + 1);
                }
            }
            "section" => self.section_rows(key, node, width, look, out, depth),
            "meter" | "sparkline" | "table" => {
                let usable = usize::from(width.saturating_sub(1));
                for line in figures::lines(node, usable, self.narrow.get()) {
                    out.push(Row {
                        line,
                        ..Row::default()
                    });
                }
                // A figure stands apart from what follows; a compact meter is a line.
                if node["style"] != "compact" {
                    out.push(Row::default());
                }
            }
            "tabs" => self.tabs_rows(key, node, width, look, out, depth),
            "list" => self.list_rows(node, width, look, out, depth),
            "row" => {
                let line = self.row_line(key, node, look, true);
                // Its `text` under the title, two lines at most, part of the row.
                let room = usize::from(width).saturating_sub(4);
                let mut under: Vec<String> = wrap(&dialog::one_line(text(&node["text"])), room)
                    .into_iter()
                    .filter(|line| !line.is_empty())
                    .collect();
                // Two lines at most, the second ending in … when there is more.
                if under.len() > 2 {
                    under.truncate(2);
                    let last = &mut under[1];
                    while dialog::width(last) + 1 > room && last.pop().is_some() {}
                    last.push('…');
                }
                let takes = node.get("on").is_some_and(|on| !on.is_null())
                    || node["actions"].as_array().is_some_and(|a| !a.is_empty());
                let mut first = match takes {
                    true => focusable(line, key, None, width),
                    false => Row {
                        line,
                        ..Row::default()
                    },
                };
                if let Some(target) = first.targets.first_mut() {
                    target.height = 1 + under.len() as u16;
                }
                out.push(first);
                let focused = self.focused(key);
                for words in under {
                    let line = Line::from(vec![
                        Span::styled(if focused { "▌" } else { " " }, Style::default().fg(BLUE)),
                        Span::styled(format!("  {words}"), Style::default().fg(MUTED)),
                    ]);
                    out.push(Row {
                        line: if focused {
                            padded(line, width, Style::default().bg(SURFACE))
                        } else {
                            line
                        },
                        ..Row::default()
                    });
                }
            }
            "notice" => {
                let line = self.notice_line(key, node, look);
                let on = node.get("on").is_some_and(|on| !on.is_null());
                if line.width() <= usize::from(width) {
                    out.push(match on {
                        true => focusable(line, key, None, width),
                        false => Row {
                            line,
                            ..Row::default()
                        },
                    });
                    return;
                }
                // Too long for a row: its text wraps under its kicker.
                let kicker = text(&node["kicker"]);
                let color = tone(&node["tone"]).unwrap_or(YELLOW);
                let lead = dialog::width(kicker) + 2;
                let lines = wrap(
                    &dialog::one_line(text(&node["text"])),
                    usize::from(width).saturating_sub(lead + 1),
                );
                for (index, words) in lines.into_iter().enumerate() {
                    let first = if index == 0 {
                        Span::styled(format!(" {kicker} "), Style::default().fg(color))
                    } else {
                        Span::raw(" ".repeat(lead))
                    };
                    let line =
                        Line::from(vec![first, Span::styled(words, Style::default().fg(FG))]);
                    out.push(if on && index == 0 {
                        focusable(line, key, None, width)
                    } else {
                        Row {
                            line,
                            ..Row::default()
                        }
                    });
                }
            }
            "text" => {
                let style = match text(&node["style"]) {
                    "title" => Style::default().fg(FG),
                    "caption" | "kicker" => Style::default().fg(MUTED),
                    _ => Style::default().fg(FG),
                };
                let style = tone(&node["tone"]).map_or(style, |color| style.fg(color));
                for line in wrap(text(&node["text"]), usize::from(width)) {
                    out.push(plain(line, style));
                }
            }
            "empty" => {
                out.push(plain(text(&node["title"]), Style::default().fg(MUTED)));
                if !text(&node["text"]).is_empty() {
                    for line in wrap(text(&node["text"]), usize::from(width)) {
                        out.push(plain(line, Style::default().fg(MUTED)));
                    }
                }
            }
            "segmented" => out.push(self.segmented_row(key, node, width)),
            "picker" => self.picker_rows(key, node, width, look, out),
            "file_tree" => self.tree_rows(key, node, width, out),
            "diff_file" => self.file_rows(key, node, width, look, out),
            "diff_hunk" => {
                let empty = HashMap::new();
                self.hunk_rows(
                    key,
                    node,
                    width,
                    HunkContext {
                        from: None,
                        threads: &empty,
                    },
                    look,
                    out,
                );
            }
            "thread" => self.thread_rows(node, width, 2, look, out),
            "toggle_row" => self.toggle_rows(key, node, width, look, out),
            "usage" => {}
            "filter_bar" if self.narrow.get() => {}
            _ => self.drawn_rows(key, width, look, out),
        }
    }

    // MARK: Drawing

    /// The rows from the scroll offset, the focused row kept in view after a
    /// key moved it, and the file whose body is in view keeping its header on
    /// top.
    pub(crate) fn draw_document(&self, buf: &mut Buffer, area: Rect, look: &Look) {
        let rows = self.rows(area.width, look);
        self.document_area.set(area);
        let height = usize::from(area.height);
        let spot = self.spot();
        let at = spot
            .as_ref()
            .and_then(|(key, item)| target_row(&rows, key, *item));
        let mut offset = self.offset.get();
        if self.follow.replace(false)
            && let Some(at) = at
        {
            // A sticky header covers the top row of a file's body.
            let top = usize::from(rows[at].file.is_some());
            if at < offset + top {
                offset = at.saturating_sub(top);
            } else if at >= offset + height {
                offset = at + 1 - height;
            }
        }
        offset = offset.min(rows.len().saturating_sub(height));
        self.offset.set(offset);
        let sticky = rows
            .get(offset)
            .and_then(|row| row.file)
            .filter(|header| *header < offset);
        let shown: Vec<usize> = match sticky {
            Some(header) => std::iter::once(header)
                .chain(offset + 1..rows.len())
                .take(height)
                .collect(),
            None => (offset..rows.len()).take(height).collect(),
        };
        let marking =
            self.marking
                .as_ref()
                .zip(spot.as_ref())
                .and_then(|((node, anchor), (key, item))| {
                    (node == key)
                        .then(|| item.map(|item| vendetta_kit::diffs::mark_range(*anchor, item)))
                        .flatten()
                        .map(|(line, end)| (node.clone(), line, end.unwrap_or(line)))
                });
        for (y, index) in shown.iter().enumerate() {
            let row = &rows[*index];
            let rect = Rect::new(area.x, area.y + y as u16, area.width, 1);
            render(buf, Paragraph::new(row.line.clone()), rect);
            for target in &row.targets {
                let at = Rect::new(
                    area.x + target.x,
                    area.y + y as u16,
                    target.width.min(area.width.saturating_sub(target.x)),
                    target
                        .height
                        .min(area.height.saturating_sub(y as u16))
                        .max(1),
                );
                self.drawn.borrow_mut().push((target.key.clone(), at));
                self.spots
                    .borrow_mut()
                    .push((target.key.clone(), target.item, at));
                let focused = spot
                    .as_ref()
                    .is_some_and(|(key, item)| *key == target.key && *item == target.item);
                let picked = marking.as_ref().is_some_and(|(node, line, end)| {
                    *node == target.key
                        && target
                            .item
                            .is_some_and(|item| item >= *line && item <= *end)
                });
                if picked {
                    buf.set_style(at, Style::default().bg(PICKED_BG));
                }
                if focused {
                    if target.width >= area.width {
                        buf.set_style(
                            at,
                            Style::default().bg(if picked { PICKED_BG } else { SURFACE }),
                        );
                        render(
                            buf,
                            Paragraph::new(Span::styled("▌", Style::default().fg(BLUE))),
                            Rect { width: 1, ..at },
                        );
                    } else {
                        buf.set_style(at, Style::default().add_modifier(Modifier::REVERSED));
                    }
                }
            }
        }
        // Where the view is in the page.
        if rows.len() > height && area.width > 2 && height > 0 {
            let thumb = (height * height / rows.len()).max(1);
            let top = (offset * height / rows.len()).min(height - thumb);
            for y in 0..height {
                let glyph = if (top..top + thumb).contains(&y) {
                    "┃"
                } else {
                    "│"
                };
                render(
                    buf,
                    Paragraph::new(Span::styled(glyph, Style::default().fg(SURFACE))),
                    Rect::new(area.right() - 1, area.y + y as u16, 1, 1),
                );
            }
        }
        // The lazy files in view that are open and not loaded: the screen asks.
        let mut wanted = Vec::new();
        for index in &shown {
            for target in &rows[*index].targets {
                if target.item.is_none()
                    && let Some(node) = self.page.nodes.get(&target.key)
                    && node["kind"] == "diff_file"
                    && node["lazy"] == true
                    && self.file_open(&target.key, node)
                    && !self.loading.contains(&target.key)
                    && !strings(&node["children"]).any(|child| {
                        self.page
                            .nodes
                            .get(child)
                            .is_some_and(|child| child["kind"] == "diff_hunk")
                    })
                {
                    wanted.push(target.key.clone());
                }
            }
        }
        *self.wanted.borrow_mut() = wanted;
    }
}

/// The row a target is on.
fn target_row(rows: &[Row], key: &str, item: Option<usize>) -> Option<usize> {
    rows.iter().position(|row| {
        row.targets
            .iter()
            .any(|target| target.key == key && target.item == item)
    })
}
