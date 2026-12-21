//! Document row builders for sections, figure grids, tabs, lists, and controls.

use super::{GAP, Row, Target, focusable, plain};
use crate::dialog::{self, BLUE, FG, MUTED, SURFACE};
use crate::plugin_page::{Height, Look, View, figures, on, text, tone};
use ratatui::prelude::*;
use serde_json::Value;

/// How tall a node that fills draws in a document.
const FILL_ROWS: u16 = 12;
/// How far a heading section's children sit in from its title line.
const INDENT: u16 = 5;
/// A heading's title column, so most terminals' subtitles line up.
const TITLE_COLUMN: usize = 8;

/// A row moved `by` columns right, with what takes the focus in it.
fn indented(mut row: Row, by: u16) -> Row {
    if row.line.width() > 0 {
        row.line
            .spans
            .insert(0, Span::raw(" ".repeat(usize::from(by))));
    }
    for target in &mut row.targets {
        target.x += by;
    }
    row
}

/// A buffer's rows as lines, each run of one style a span.
fn lines_of(buf: &Buffer) -> Vec<Line<'static>> {
    let area = buf.area;
    (area.top()..area.bottom())
        .map(|y| {
            let mut spans: Vec<Span<'static>> = Vec::new();
            let mut run = String::new();
            let mut style = Style::default();
            for x in area.left()..area.right() {
                let cell = &buf[(x, y)];
                let here = cell.style();
                if here != style && !run.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut run), style));
                }
                style = here;
                run.push_str(cell.symbol());
            }
            if !run.is_empty() {
                spans.push(Span::styled(run, style));
            }
            Line::from(spans)
        })
        .collect()
}

impl View {
    /// A section: its title line, then its children while open. A section
    /// with a subtitle, tone, or trailing meters is a heading: a tone dot,
    /// the subtitle beside the title (under it when there is no room), the
    /// compact meters at the end of the line (under it when narrow), and its
    /// children indented beneath; with nothing beneath it, it opens to nothing
    /// and takes no focus. A section in a section is a quieter label.
    pub(super) fn section_rows(
        &self,
        key: &str,
        node: &Value,
        width: u16,
        look: &Look,
        out: &mut Vec<Row>,
        depth: usize,
    ) {
        let children = self.children(node, "children", look);
        let subtitle = dialog::one_line(text(&node["subtitle"])).into_owned();
        if children.is_empty() && subtitle.is_empty() {
            return;
        }
        let heading = !subtitle.is_empty()
            || tone(&node["tone"]).is_some()
            || node["trailing"]
                .as_array()
                .is_some_and(|keys| !keys.is_empty());
        // A blank line sets it apart from what comes before, but for a
        // heading of one line under another.
        if out.last().is_some_and(|row| row.line.width() > 0)
            && self.heading_end.get() != Some(out.len())
        {
            out.push(Row::default());
        }
        let openable = Self::folds(node) && !children.is_empty();
        let open = !Self::folds(node) || self.section_open(key, node);
        let nested = self.section_depth.get() > 0;
        let lines = if heading {
            self.heading_lines(node, &subtitle, openable, open, width, look)
        } else if openable {
            vec![Line::from(vec![
                Span::raw(" "),
                Span::styled(if open { "▾ " } else { "▸ " }, Style::default().fg(MUTED)),
                Span::styled(text(&node["title"]).to_owned(), Style::default().fg(FG)),
            ])]
        } else if nested {
            vec![Line::styled(
                text(&node["title"]).to_owned(),
                Style::default().fg(MUTED),
            )]
        } else {
            vec![Line::styled(
                text(&node["title"]).to_owned(),
                Style::default().fg(FG),
            )]
        };
        let count = lines.len();
        for (index, line) in lines.into_iter().enumerate() {
            if index == 0 && openable {
                let mut row = focusable(line, key, None, width);
                row.targets[0].height = count as u16;
                out.push(row);
            } else {
                out.push(Row {
                    line,
                    ..Row::default()
                });
            }
        }
        if !open || children.is_empty() {
            if count == 1 {
                self.heading_end.set(Some(out.len()));
            }
            return;
        }
        self.section_depth.set(self.section_depth.get() + 1);
        if heading {
            // An open heading stands apart from what it holds.
            out.push(Row::default());
            let mut inner = Vec::new();
            for child in &children {
                self.node_rows(
                    child,
                    width.saturating_sub(INDENT),
                    look,
                    &mut inner,
                    depth + 1,
                );
            }
            out.extend(inner.into_iter().map(|row| indented(row, INDENT)));
        } else {
            for child in &children {
                self.node_rows(child, width, look, out, depth + 1);
            }
        }
        self.section_depth.set(self.section_depth.get() - 1);
    }

    /// A heading section's title line, and the lines under it when its
    /// subtitle or meters do not fit beside the title.
    fn heading_lines(
        &self,
        node: &Value,
        subtitle: &str,
        openable: bool,
        open: bool,
        width: u16,
        look: &Look,
    ) -> Vec<Line<'static>> {
        // The last column is the scroll bar's.
        let usable = usize::from(width.saturating_sub(1));
        let muted = node["tone"] == "muted";
        let dot = match tone(&node["tone"]) {
            Some(color) => Span::styled("● ", Style::default().fg(color)),
            None => Span::raw("  "),
        };
        let chevron = match (openable, open) {
            (false, _) => "  ",
            (true, true) => "▾ ",
            (true, false) => "▸ ",
        };
        let lead = 1 + 2 + 2;
        let title = dialog::head(
            &dialog::one_line(text(&node["title"])),
            usable.saturating_sub(lead).max(1),
        );
        let mut first = vec![
            Span::raw(" "),
            Span::styled(chevron, Style::default().fg(MUTED)),
            dot,
            Span::styled(
                title.clone(),
                Style::default().fg(if muted { MUTED } else { FG }),
            ),
        ];
        let title_width = lead + dialog::width(&title);
        let meters: Vec<Vec<Span<'static>>> = self
            .children(node, "trailing", look)
            .iter()
            .filter_map(|key| self.page.nodes.get(key))
            .filter(|meter| meter["kind"] == "meter")
            .map(figures::compact)
            .collect();
        let meters_width = if meters.is_empty() {
            0
        } else {
            meters.len() * figures::COMPACT + (meters.len() - 1) * figures::COMPACT_GAP
        };
        let beside = |used: usize| meters_width == 0 || used + GAP + meters_width <= usable;
        let subtitle_width = dialog::width(subtitle);
        let with_subtitle = title_width + GAP + subtitle_width;
        let subtitle_span = |room: usize| {
            Span::styled(
                dialog::head(subtitle, room.max(1)),
                Style::default().fg(MUTED),
            )
        };
        let trailing = |first: &mut Vec<Span<'static>>, used: usize| {
            first.push(Span::raw(
                " ".repeat(usable.saturating_sub(used + meters_width)),
            ));
            for (index, meter) in meters.iter().enumerate() {
                if index > 0 {
                    first.push(Span::raw(" ".repeat(figures::COMPACT_GAP)));
                }
                first.extend(meter.iter().cloned());
            }
        };
        let wide = !self.narrow.get();
        let under = " ".repeat(lead);
        let mut lines = Vec::new();
        if wide && (subtitle.is_empty() || with_subtitle <= usable) && beside(with_subtitle) {
            // All on one line.
            let mut used = title_width;
            if !subtitle.is_empty() {
                // Short titles take the same room, so subtitles line up.
                let room = (lead + TITLE_COLUMN).saturating_sub(title_width);
                let room = if with_subtitle + room <= usable && beside(with_subtitle + room) {
                    room
                } else {
                    0
                };
                first.push(Span::raw(" ".repeat(GAP + room)));
                first.push(subtitle_span(subtitle_width));
                used = with_subtitle + room;
            }
            if !meters.is_empty() {
                trailing(&mut first, used);
            }
            lines.push(Line::from(first));
            return lines;
        }
        if wide && !meters.is_empty() && beside(title_width) {
            // The meters beside the title, the subtitle under it.
            trailing(&mut first, title_width);
            lines.push(Line::from(first));
            lines.push(Line::from(vec![
                Span::raw(under.clone()),
                subtitle_span(usable.saturating_sub(lead)),
            ]));
            return lines;
        }
        lines.push(Line::from(first));
        if !subtitle.is_empty() {
            lines.push(Line::from(vec![
                Span::raw(under.clone()),
                subtitle_span(usable.saturating_sub(lead)),
            ]));
        }
        // The meters under the title, as many to a line as fit.
        let room = usable.saturating_sub(lead);
        let mut line = vec![Span::raw(under.clone())];
        let mut used = 0;
        for meter in meters {
            let needs = figures::COMPACT + if used > 0 { figures::COMPACT_GAP } else { 0 };
            if used > 0 && used + needs > room {
                lines.push(Line::from(std::mem::replace(
                    &mut line,
                    vec![Span::raw(under.clone())],
                )));
                used = 0;
            }
            if used > 0 {
                line.push(Span::raw(" ".repeat(figures::COMPACT_GAP)));
            }
            used += figures::COMPACT + if used > 0 { figures::COMPACT_GAP } else { 0 };
            line.extend(meter);
        }
        if used > 0 {
            lines.push(Line::from(line));
        }
        lines
    }

    /// Whether a grid holds only figures, which stand side by side.
    pub(super) fn figure_grid(&self, node: &Value, look: &Look) -> bool {
        let children = self.children(node, "children", look);
        !children.is_empty()
            && children.iter().all(|child| {
                self.page
                    .nodes
                    .get(child)
                    .is_some_and(|child| figures::is_figure(child) && child["style"] != "compact")
            })
    }

    /// A grid of figures: as many columns as `min_width` allows, each row
    /// of cells as tall as its tallest, a blank line under each.
    pub(super) fn grid_rows(&self, node: &Value, width: u16, look: &Look, out: &mut Vec<Row>) {
        let usable = usize::from(width.saturating_sub(1));
        let children = self.children(node, "children", look);
        let least = node["min_width"].as_u64().unwrap_or(30).clamp(10, 200) as usize;
        let columns = ((usable + GAP) / (least + GAP)).clamp(1, children.len().max(1));
        let cell = (usable.saturating_sub(GAP * (columns - 1)) / columns).max(1);
        let narrow = self.narrow.get();
        for chunk in children.chunks(columns) {
            let cells: Vec<Vec<Line<'static>>> = chunk
                .iter()
                .map(|child| figures::lines(&self.page.nodes[child], cell, narrow))
                .collect();
            let height = cells.iter().map(Vec::len).max().unwrap_or(0);
            for index in 0..height {
                let mut spans: Vec<Span<'static>> = Vec::new();
                for (at, lines) in cells.iter().enumerate() {
                    if at > 0 {
                        spans.push(Span::raw(" ".repeat(GAP)));
                    }
                    let line = lines.get(index).cloned().unwrap_or_default();
                    let used = line.width();
                    spans.extend(line.spans);
                    if at + 1 < cells.len() && used < cell {
                        spans.push(Span::raw(" ".repeat(cell - used)));
                    }
                }
                out.push(Row {
                    line: Line::from(spans),
                    ..Row::default()
                });
            }
            out.push(Row::default());
        }
    }

    /// A node drawn as on a page with lanes, its rows taken from the
    /// buffer, with what took the focus there.
    pub(super) fn drawn_rows(&self, key: &str, width: u16, look: &Look, out: &mut Vec<Row>) {
        let rows = match self.height(key, look) {
            Height::Rows(rows) => rows,
            Height::Fill => FILL_ROWS,
        };
        if rows == 0 || width == 0 {
            return;
        }
        let area = Rect::new(0, 0, width, rows);
        let mut buf = Buffer::empty(area);
        let before = self.drawn.borrow().len();
        self.draw_node(&mut buf, area, key, look);
        let taken: Vec<(String, Rect)> = self.drawn.borrow_mut().drain(before..).collect();
        let first = out.len();
        out.extend(lines_of(&buf).into_iter().map(|line| Row {
            line,
            ..Row::default()
        }));
        for (key, rect) in taken {
            if let Some(row) = out.get_mut(first + usize::from(rect.y)) {
                row.targets.push(Target {
                    key,
                    item: None,
                    x: rect.x,
                    width: rect.width,
                    height: rect.height.max(1),
                });
            }
        }
    }

    /// Children side by side, each its share of the width.
    pub(super) fn row_of(
        &self,
        node: &Value,
        width: u16,
        look: &Look,
        out: &mut Vec<Row>,
        depth: usize,
    ) {
        let children = self.children(node, "children", look);
        if children.is_empty() {
            return;
        }
        let parts = Layout::horizontal(
            children
                .iter()
                .map(|_| Constraint::Fill(1))
                .collect::<Vec<_>>(),
        )
        .spacing(2)
        .split(Rect::new(0, 0, width, 1));
        let columns: Vec<(Rect, Vec<Row>)> = children
            .iter()
            .zip(parts.iter())
            .map(|(child, part)| {
                let mut rows = Vec::new();
                self.node_rows(child, part.width, look, &mut rows, depth + 1);
                (*part, rows)
            })
            .collect();
        let height = columns
            .iter()
            .map(|(_, rows)| rows.len())
            .max()
            .unwrap_or(0);
        for index in 0..height {
            let mut row = Row::default();
            let mut x = 0;
            for (part, rows) in &columns {
                if part.x > x {
                    row.line
                        .spans
                        .push(Span::raw(" ".repeat(usize::from(part.x - x))));
                }
                x = part.x;
                if let Some(cell) = rows.get(index) {
                    let shown: Vec<Span<'static>> = cell.line.spans.clone();
                    let used = Line::from(shown.clone()).width() as u16;
                    row.line.spans.extend(shown);
                    x += used.min(part.width);
                    row.targets.extend(cell.targets.iter().map(|target| Target {
                        x: target.x + part.x,
                        ..target.clone()
                    }));
                }
            }
            out.push(row);
        }
    }

    pub(super) fn tabs_rows(
        &self,
        key: &str,
        node: &Value,
        width: u16,
        look: &Look,
        out: &mut Vec<Row>,
        depth: usize,
    ) {
        let Some((open, bar)) = self.tab_bar(key, node, look) else {
            return;
        };
        out.push(Row {
            line: bar,
            ..Row::default()
        });
        self.node_rows(&open, width, look, out, depth + 1);
    }

    /// A list outside lanes: its title, then whole rows.
    pub(super) fn list_rows(
        &self,
        node: &Value,
        width: u16,
        look: &Look,
        out: &mut Vec<Row>,
        depth: usize,
    ) {
        let children = self.children(node, "children", look);
        if children.is_empty() && text(&node["empty"]).is_empty() {
            return;
        }
        let title = text(&node["title"]);
        if !title.is_empty() {
            out.push(plain(title, Style::default().fg(FG)));
        }
        if children.is_empty() {
            out.push(plain(
                format!("  {}", text(&node["empty"])),
                Style::default().fg(MUTED),
            ));
        }
        for child in children {
            self.node_rows(&child, width, look, out, depth + 1);
        }
        out.push(Row::default());
    }

    /// A segmented control: its options in a row, the page's own selected;
    /// each option's `short` label when the row is too narrow for its full ones.
    pub(super) fn segmented_row(&self, key: &str, node: &Value, width: u16) -> Row {
        let full = self.segmented_line(key, node, false);
        if full.line.width() <= usize::from(width) {
            return full;
        }
        self.segmented_line(key, node, true)
    }

    fn segmented_line(&self, key: &str, node: &Value, short: bool) -> Row {
        let mut row = Row::default();
        let mut x = 0u16;
        let push = |row: &mut Row, span: Span<'static>, x: &mut u16| {
            *x += span.width() as u16;
            row.line.spans.push(span);
        };
        let label = text(&node["label"]);
        if !label.is_empty() {
            push(
                &mut row,
                Span::styled(format!("{label}  "), Style::default().fg(MUTED)),
                &mut x,
            );
        }
        for (index, option) in node["options"].as_array().into_iter().flatten().enumerate() {
            if index > 0 {
                push(
                    &mut row,
                    Span::styled("│", Style::default().fg(SURFACE)),
                    &mut x,
                );
            }
            let count = option["count"]
                .as_u64()
                .map(|count| format!(" {count}"))
                .unwrap_or_default();
            let label = match text(&option["short"]) {
                short_label if short && !short_label.is_empty() => short_label,
                _ => text(&option["label"]),
            };
            let words = format!(" {label}{count} ");
            let selected = option["selected"] == true;
            let style = if selected {
                Style::default().fg(BLUE).underlined()
            } else {
                Style::default().fg(FG)
            };
            let start = x;
            push(&mut row, Span::styled(words, style), &mut x);
            if !selected && on(&option["on"]).is_some() {
                row.targets.push(Target {
                    key: key.to_owned(),
                    item: Some(index),
                    x: start,
                    width: x - start,
                    height: 1,
                });
            }
        }
        row
    }

    /// A picker: closed, a line of its label and the chosen option's, which
    /// Enter opens; open, a row for each option under it, its label and its
    /// spans, the chosen one marked.
    pub(super) fn picker_rows(
        &self,
        key: &str,
        node: &Value,
        width: u16,
        look: &Look,
        out: &mut Vec<Row>,
    ) {
        let options: Vec<&Value> = node["options"].as_array().into_iter().flatten().collect();
        let Some(chosen) = options
            .iter()
            .find(|option| option["selected"] == true)
            .or(options.first())
        else {
            return;
        };
        let open = self.opened.get(key).copied().unwrap_or(false);
        let label = text(&node["label"]);
        let mut spans = vec![Span::raw(" ")];
        if !label.is_empty() {
            spans.push(Span::styled(
                format!("{label}  "),
                Style::default().fg(MUTED),
            ));
        }
        spans.push(Span::styled(
            format!(
                "{} {}",
                dialog::one_line(text(&chosen["label"])),
                if open { "▴" } else { "▾" }
            ),
            Style::default().fg(BLUE),
        ));
        out.push(focusable(Line::from(spans), key, None, width));
        if !open {
            return;
        }
        for (index, option) in options.iter().enumerate() {
            let selected = option["selected"] == true;
            if !selected && on(&option["on"]).is_none() {
                continue;
            }
            let mut spans = vec![
                Span::raw("   "),
                Span::styled(
                    if selected { "✓ " } else { "  " },
                    Style::default().fg(BLUE),
                ),
                Span::styled(
                    format!("{}  ", dialog::one_line(text(&option["label"]))),
                    if selected {
                        Style::default().fg(BLUE)
                    } else {
                        Style::default().fg(FG)
                    },
                ),
            ];
            for (at, part) in self.spans(option, look).into_iter().enumerate() {
                if at > 0 {
                    spans.push(Span::raw(" "));
                }
                spans.push(part);
            }
            out.push(focusable(Line::from(spans), key, Some(index), width));
        }
    }
}
