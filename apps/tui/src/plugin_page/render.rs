//! Generic layout, header, filter bar, list, row, notice, strip, and tab rendering.

use super::*;

impl View {
    pub(crate) fn draw(&self, frame: &mut Frame, area: Rect, look: &Look) {
        self.draw_into(frame.buffer_mut(), area, look);
    }

    pub(crate) fn draw_into(&self, buf: &mut Buffer, area: Rect, look: &Look) {
        self.narrow.set(area.width < NARROW_BELOW);
        self.drawn.borrow_mut().clear();
        self.document.set(false);
        if needs_update(&self.page) {
            render(
                buf,
                Paragraph::new(Line::styled(
                    "Update Vendetta to see this page.",
                    Style::default().fg(MUTED),
                )),
                area,
            );
            return;
        }
        if self.is_document(look) {
            self.document.set(true);
            self.spots.borrow_mut().clear();
            self.draw_document(buf, area, look);
            return;
        }
        self.draw_node(buf, area, &self.page.root, look);
    }

    /// The nodes that take the focus, as last drawn.
    pub(crate) fn focusable(&self) -> Vec<(String, Rect)> {
        self.drawn.borrow().clone()
    }

    pub(super) fn height(&self, key: &str, look: &Look) -> Height {
        let Some(node) = self.shown(key, look) else {
            return Height::Rows(0);
        };
        match text(&node["kind"]) {
            "stack" if node["style"] == "strip" => Height::Rows(1),
            "stack" if node["axis"] == "row" => Height::Rows(
                self.children(node, "children", look)
                    .iter()
                    .map(|child| match self.height(child, look) {
                        Height::Rows(rows) => rows,
                        Height::Fill => 1,
                    })
                    .max()
                    .unwrap_or(0),
            ),
            "stack" | "tab" => {
                let mut rows = 0u16;
                for child in self.children(node, "children", look) {
                    match self.height(&child, look) {
                        Height::Rows(child) => rows = rows.saturating_add(child),
                        Height::Fill => return Height::Fill,
                    }
                }
                Height::Rows(rows)
            }
            "lanes" | "grid" | "sections" | "tabs" => Height::Fill,
            "list" => {
                let shown = self.children(node, "children", look).len() as u16;
                if shown == 0 && text(&node["empty"]).is_empty() {
                    Height::Rows(0)
                } else {
                    let title = u16::from(!text(&node["title"]).is_empty());
                    Height::Rows(title + shown.max(1))
                }
            }
            "section" => Height::Rows(
                1 + self
                    .children(node, "children", look)
                    .iter()
                    .map(|child| match self.height(child, look) {
                        Height::Rows(rows) => rows,
                        Height::Fill => 3,
                    })
                    .sum::<u16>(),
            ),
            "empty" => Height::Rows(if text(&node["text"]).is_empty() { 1 } else { 2 }),
            "agent" => Height::Rows(self.card_height(key, node, look)),
            "toggle_row" => Height::Rows(Self::toggle_height(node)),
            "usage" => Height::Rows(0),
            "meter" | "sparkline" | "table" => {
                Height::Rows(figures::lines(node, 80, self.narrow.get()).len() as u16)
            }
            "filter_bar" if self.narrow.get() => Height::Rows(0),
            _ => Height::Rows(1),
        }
    }

    pub(super) fn draw_node(&self, buf: &mut Buffer, area: Rect, key: &str, look: &Look) {
        if area.is_empty() {
            return;
        }
        let Some(node) = self.shown(key, look) else {
            return;
        };
        match text(&node["kind"]) {
            "stack" if node["style"] == "strip" => self.draw_strip(buf, area, node, look),
            "stack" if node["axis"] == "row" => {
                let children = self.children(node, "children", look);
                let parts = Layout::horizontal(
                    children
                        .iter()
                        .map(|_| Constraint::Fill(1))
                        .collect::<Vec<_>>(),
                )
                .spacing(2)
                .split(area);
                for (child, part) in children.iter().zip(parts.iter()) {
                    self.draw_node(buf, *part, child, look);
                }
            }
            "stack" | "tab" => self.draw_column(buf, area, node, look),
            "lanes" => self.draw_lanes(buf, area, key, node, look),
            "lane" => self.draw_lane(buf, area, key, node, look, true),
            "list" => self.draw_list(buf, area, node, look),
            "grid" => {
                let min = node["min_width"].as_u64().unwrap_or(30).max(10) as u16;
                let columns = (area.width / min).max(1);
                let children = self.children(node, "children", look);
                let rows = children.chunks(usize::from(columns)).count().max(1) as u16;
                let row_height = (area.height / rows).max(1);
                for (index, child) in children.iter().enumerate() {
                    let (row, column) = (index as u16 / columns, index as u16 % columns);
                    let width = area.width / columns;
                    let cell = Rect::new(
                        area.x + column * width,
                        area.y + row * row_height,
                        width.saturating_sub(1),
                        row_height,
                    )
                    .intersection(area);
                    self.draw_node(buf, cell, child, look);
                }
            }
            "sections" => self.draw_column(buf, area, node, look),
            "section" => {
                let title = Rect { height: 1, ..area };
                let provider = text(&node["provider"]);
                let line = if provider.is_empty() {
                    Line::styled(text(&node["title"]).to_owned(), Style::default().fg(FG))
                } else {
                    let (badge, color) = look.icons.badge(provider);
                    Line::from(vec![
                        Span::styled(format!("{badge} "), Style::default().fg(color)),
                        Span::styled(text(&node["title"]).to_owned(), Style::default().fg(FG)),
                    ])
                };
                render(buf, Paragraph::new(line), title);
                let rest = Rect {
                    y: area.y + 1,
                    height: area.height.saturating_sub(1),
                    ..area
                };
                self.draw_column(buf, rest, node, look);
            }
            "tabs" => self.draw_tabs(buf, area, key, node, look),
            "header" => self.draw_header(buf, area, node, look),
            "text" => {
                let style = match text(&node["style"]) {
                    "title" => Style::default().fg(FG),
                    "caption" | "kicker" => Style::default().fg(MUTED),
                    _ => Style::default().fg(FG),
                };
                let style = tone(&node["tone"]).map_or(style, |color| style.fg(color));
                render(
                    buf,
                    Paragraph::new(Line::styled(
                        dialog::one_line(text(&node["text"])).into_owned(),
                        style,
                    )),
                    area,
                );
            }
            "badge" => {
                let shown = match node["count"].as_u64() {
                    Some(count) => count.to_string(),
                    None => text(&node["text"]).to_owned(),
                };
                render(
                    buf,
                    Paragraph::new(Span::styled(
                        shown,
                        Style::default().fg(tone(&node["tone"]).unwrap_or(MUTED)),
                    )),
                    area,
                );
            }
            "button" => {
                let line = self.button_line(key, node);
                let width = line.width() as u16;
                let at = Rect {
                    width: width.min(area.width),
                    height: 1,
                    ..area
                };
                render(buf, Paragraph::new(line), at);
                self.drawn.borrow_mut().push((key.to_owned(), at));
            }
            "row" => self.draw_row(buf, area, key, node, look, false),
            "notice" => self.draw_notice(buf, area, key, node, look),
            "filter_bar" => self.draw_filter_bar(buf, area, look),
            "empty" => {
                let mut lines = vec![Line::styled(
                    text(&node["title"]).to_owned(),
                    Style::default().fg(MUTED),
                )];
                if !text(&node["text"]).is_empty() {
                    lines.push(Line::styled(
                        text(&node["text"]).to_owned(),
                        Style::default().fg(MUTED),
                    ));
                }
                render(buf, Paragraph::new(lines), area);
            }
            "agent" => self.draw_card(buf, area, key, node, look),
            "toggle_row" => self.draw_toggle(buf, area, key, node, look),
            "meter" | "sparkline" | "table" => render(
                buf,
                Paragraph::new(figures::lines(
                    node,
                    usize::from(area.width),
                    self.narrow.get(),
                )),
                area,
            ),
            _ => {}
        }
    }

    /// Children one under another, each its height and those that fill
    /// sharing the rest.
    fn draw_column(&self, buf: &mut Buffer, area: Rect, node: &Value, look: &Look) {
        let children = self.children(node, "children", look);
        let heights: Vec<Height> = children
            .iter()
            .map(|child| self.height(child, look))
            .collect();
        let constraints: Vec<Constraint> = heights
            .iter()
            .map(|height| match height {
                Height::Rows(rows) => Constraint::Length(*rows),
                Height::Fill => Constraint::Fill(1),
            })
            .collect();
        let parts = Layout::vertical(constraints).split(area);
        for (child, part) in children.iter().zip(parts.iter()) {
            self.draw_node(buf, *part, child, look);
        }
    }

    fn draw_header(&self, buf: &mut Buffer, area: Rect, node: &Value, look: &Look) {
        let mut spans = vec![Span::styled(
            text(&node["title"]).to_owned(),
            Style::default().fg(FG),
        )];
        if !self.narrow.get() && !text(&node["subtitle"]).is_empty() {
            spans.push(Span::styled(
                format!("  {}", text(&node["subtitle"])),
                Style::default().fg(MUTED),
            ));
        }
        if node["search"] == true && (self.searching || !self.filter.query.is_empty()) {
            spans.push(Span::styled("  / ", Style::default().fg(BLUE)));
            spans.push(Span::styled(
                self.filter.query.clone(),
                Style::default().fg(FG),
            ));
            if self.searching {
                spans.push(Span::styled("█", Style::default().fg(BLUE)));
            }
        }
        let trailing = self.children(node, "trailing", look);
        let buttons: Vec<(String, Line)> = trailing
            .iter()
            .filter_map(|key| {
                let node = self.page.nodes.get(key)?;
                (node["kind"] == "button").then(|| (key.clone(), self.button_line(key, node)))
            })
            .collect();
        let right: u16 = buttons
            .iter()
            .map(|(_, line)| line.width() as u16 + 1)
            .sum();
        render(
            buf,
            Paragraph::new(Line::from(spans)),
            Rect {
                width: area.width.saturating_sub(right),
                height: 1,
                ..area
            },
        );
        let mut x = area.right().saturating_sub(right);
        for (key, line) in buttons {
            let width = line.width() as u16;
            let at = Rect::new(x, area.y, width, 1).intersection(area);
            render(buf, Paragraph::new(line), at);
            self.drawn.borrow_mut().push((key, at));
            x += width + 1;
        }
    }

    fn button_line(&self, key: &str, node: &Value) -> Line<'static> {
        let focused = self.focused(key);
        let label = text(&node["label"]);
        let style = match text(&node["style"]) {
            "primary" => Style::default().fg(FG).bg(dialog::STRONG),
            "ghost" => Style::default().fg(BLUE),
            _ => Style::default().fg(FG).bg(SURFACE),
        };
        let style = if focused {
            style.fg(FG).bg(dialog::FOCUS)
        } else {
            style
        };
        let icon = if text(&node["icon"]["symbol"]) == "plus" {
            "+ "
        } else {
            ""
        };
        Line::from(Span::styled(format!(" {icon}{label} "), style))
    }

    fn draw_filter_bar(&self, buf: &mut Buffer, area: Rect, _look: &Look) {
        let mut spans = Vec::new();
        for facet in self.facets() {
            if facet.toggle
                && let Some((value, on_label)) = facet.options.first()
            {
                let on = self
                    .filter
                    .facets
                    .get(&facet.id)
                    .is_some_and(|picked| picked.contains(value));
                let side = |label: &str, active: bool| {
                    Span::styled(
                        format!(" {label} "),
                        if active {
                            Style::default().fg(BLUE).reversed()
                        } else {
                            Style::default().fg(MUTED)
                        },
                    )
                };
                spans.push(side(&facet.label, !on));
                spans.push(side(on_label, on));
                spans.push(Span::raw("   "));
                continue;
            }
            let picked = self
                .filter
                .facets
                .get(&facet.id)
                .filter(|picked| !picked.is_empty());
            let words = match picked {
                Some(picked) => picked
                    .iter()
                    .map(|value| {
                        facet
                            .options
                            .iter()
                            .find(|(option, _)| option == value)
                            .map_or(value.as_str(), |(_, label)| label.as_str())
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                None => "all".to_owned(),
            };
            spans.push(Span::styled(
                format!("{}: ", facet.label),
                Style::default().fg(MUTED),
            ));
            spans.push(Span::styled(
                words,
                if picked.is_some() {
                    Style::default().fg(BLUE)
                } else {
                    Style::default().fg(FG)
                },
            ));
            spans.push(Span::raw("   "));
        }
        render(buf, Paragraph::new(Line::from(spans)), area);
    }

    fn draw_list(&self, buf: &mut Buffer, area: Rect, node: &Value, look: &Look) {
        let mut area = area;
        let title = text(&node["title"]);
        if !title.is_empty() {
            render(
                buf,
                Paragraph::new(Line::styled(title.to_owned(), Style::default().fg(FG))),
                Rect { height: 1, ..area },
            );
            area.y += 1;
            area.height = area.height.saturating_sub(1);
        }
        let children = self.children(node, "children", look);
        if children.is_empty() {
            render(
                buf,
                Paragraph::new(Line::styled(
                    format!("  {}", text(&node["empty"])),
                    Style::default().fg(MUTED),
                )),
                Rect { height: 1, ..area },
            );
            return;
        }
        for (row, child) in children.iter().enumerate() {
            let line = Rect {
                y: area.y + row as u16,
                height: 1,
                ..area
            };
            if line.y >= area.bottom() {
                break;
            }
            match self.page.nodes.get(child) {
                Some(child_node) if child_node["kind"] == "row" => {
                    self.draw_row(buf, line, child, child_node, look, true)
                }
                _ => self.draw_node(buf, line, child, look),
            }
        }
    }

    /// A row's or a strip part's inline parts.
    pub(super) fn spans(&self, node: &Value, look: &Look) -> Vec<Span<'static>> {
        node["spans"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|span| {
                let style = tone(&span["tone"])
                    .map_or(Style::default().fg(FG), |color| Style::default().fg(color));
                let style = if span["faint"] == true {
                    style.fg(MUTED)
                } else {
                    style
                };
                match span["time"].as_i64() {
                    Some(ms) => {
                        let words = match text(&span["style"]) {
                            "age" => ago(ms, look.now),
                            _ => when(ms, span["all_day"] == true, look.now),
                        };
                        Span::styled(words, style)
                    }
                    None => Span::styled(text(&span["text"]).to_owned(), style),
                }
            })
            .collect()
    }

    fn draw_row(
        &self,
        buf: &mut Buffer,
        area: Rect,
        key: &str,
        node: &Value,
        look: &Look,
        listed: bool,
    ) {
        let line = self.row_line(key, node, look, listed);
        render(buf, Paragraph::new(line), area);
        if node.get("on").is_some_and(|on| !on.is_null()) {
            self.drawn.borrow_mut().push((key.to_owned(), area));
        }
    }

    pub(super) fn row_line(
        &self,
        key: &str,
        node: &Value,
        look: &Look,
        listed: bool,
    ) -> Line<'static> {
        let focused = self.focused(key);
        let mut spans = vec![Span::styled(
            if focused { "▌" } else { " " },
            Style::default().fg(BLUE),
        )];
        if let Some((_, color)) = look.project(&node["project"]) {
            spans.push(Span::styled("▍", Style::default().fg(color)));
        }
        let kicker = text(&node["kicker"]);
        if !kicker.is_empty() {
            spans.push(Span::styled(
                format!("{kicker} "),
                Style::default().fg(tone(&node["tone"]).unwrap_or(MUTED)),
            ));
        }
        let mut parts = self.spans(node, look);
        // A row with an icon, such as an app's tile, leads with its name; the
        // others with their first part, such as when.
        let listed = listed && node.get("icon").is_none_or(Value::is_null);
        if listed && !parts.is_empty() {
            // The first part leads, in the row's tone; a faint one, such as
            // a change's branch or a commit's hash, stays faint.
            let lead = parts.remove(0);
            let faint = node["spans"][0]["faint"] == true;
            let color = tone(&node["tone"]).unwrap_or(if faint { MUTED } else { FG });
            spans.push(Span::styled(
                format!("{} ", lead.content),
                lead.style.fg(color),
            ));
        }
        let title = text(&node["title"]);
        if !title.is_empty() {
            spans.push(Span::styled(
                format!("{} ", dialog::one_line(title)),
                Style::default().fg(FG),
            ));
        }
        // Its parts a space apart, as the apps set them apart.
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw(" "));
            }
            spans.push(part);
        }
        if let Some((name, _)) = look.project(&node["project"]) {
            spans.push(Span::styled(
                format!(" · {name}"),
                Style::default().fg(MUTED),
            ));
        }
        let line = Line::from(spans);
        if focused {
            line.style(Style::default().bg(SURFACE))
        } else {
            line
        }
    }

    fn draw_notice(&self, buf: &mut Buffer, area: Rect, key: &str, node: &Value, look: &Look) {
        let line = self.notice_line(key, node, look);
        render(buf, Paragraph::new(line), Rect { height: 1, ..area });
        if node.get("on").is_some_and(|on| !on.is_null()) {
            self.drawn
                .borrow_mut()
                .push((key.to_owned(), Rect { height: 1, ..area }));
        }
    }

    pub(super) fn notice_line(&self, key: &str, node: &Value, look: &Look) -> Line<'static> {
        let focused = self.focused(key);
        let color = tone(&node["tone"]).unwrap_or(YELLOW);
        let mut spans = vec![
            Span::styled(if focused { "▌" } else { " " }, Style::default().fg(BLUE)),
            Span::styled(
                format!("{} ", text(&node["kicker"])),
                Style::default().fg(color),
            ),
            Span::styled(
                dialog::one_line(text(&node["text"])).into_owned(),
                Style::default().fg(FG),
            ),
        ];
        if let Some((name, project)) = look.project(&node["project"]) {
            spans.push(Span::styled("  ▍", Style::default().fg(project)));
            spans.push(Span::styled(name, Style::default().fg(MUTED)));
        }
        let line = Line::from(spans);
        if focused {
            line.style(Style::default().bg(SURFACE))
        } else {
            line
        }
    }

    /// A footer bar: each part a kicker and its parts, `│` between them.
    fn draw_strip(&self, buf: &mut Buffer, area: Rect, node: &Value, look: &Look) {
        let mut x = area.x;
        for (index, child) in self.children(node, "children", look).iter().enumerate() {
            let Some(part) = self.page.nodes.get(child) else {
                continue;
            };
            if part["kind"] != "row" {
                continue;
            }
            let focused = self.focused(child);
            let mut spans = Vec::new();
            if index > 0 {
                spans.push(Span::styled(" │ ", Style::default().fg(SURFACE)));
            }
            let kicker = text(&part["kicker"]);
            if !kicker.is_empty() {
                spans.push(Span::styled(
                    format!("{kicker} "),
                    Style::default().fg(MUTED),
                ));
            }
            let title = text(&part["title"]);
            if !title.is_empty() {
                spans.push(Span::styled(format!("{title} "), Style::default().fg(FG)));
            }
            for span in self.spans(part, look) {
                spans.push(Span::styled(format!("{} ", span.content), span.style));
            }
            let line = Line::from(spans);
            let width = (line.width() as u16).min(area.right().saturating_sub(x));
            let at = Rect::new(x, area.y, width, 1);
            let line = if focused {
                line.style(Style::default().bg(SURFACE))
            } else {
                line
            };
            render(buf, Paragraph::new(line), at);
            if part.get("on").is_some_and(|on| !on.is_null()) {
                self.drawn.borrow_mut().push((child.clone(), at));
            }
            x += width;
            if x >= area.right() {
                break;
            }
        }
    }

    fn draw_tabs(&self, buf: &mut Buffer, area: Rect, key: &str, node: &Value, look: &Look) {
        let Some((open, bar)) = self.tab_bar(key, node, look) else {
            return;
        };
        render(buf, Paragraph::new(bar), Rect { height: 1, ..area });
        let rest = Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1),
            ..area
        };
        self.draw_node(buf, rest, &open, look);
    }

    /// A tabs node's open tab, and the bar of its tabs' titles, that one
    /// marked; `None` without tabs.
    pub(super) fn tab_bar(
        &self,
        key: &str,
        node: &Value,
        look: &Look,
    ) -> Option<(String, Line<'static>)> {
        let tabs: Vec<String> = self
            .children(node, "children", look)
            .into_iter()
            .filter(|tab| self.page.nodes[tab]["kind"] == "tab")
            .collect();
        let open = self
            .tabs
            .get(key)
            .copied()
            .unwrap_or(0)
            .min(tabs.len().checked_sub(1)?);
        let spans: Vec<Span> = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let title = format!(" {} ", text(&self.page.nodes[tab]["title"]));
                if index == open {
                    Span::styled(title, Style::default().fg(BLUE).underlined())
                } else {
                    Span::styled(title, Style::default().fg(MUTED))
                }
            })
            .collect();
        Some((tabs[open].clone(), Line::from(spans)))
    }
}
