//! Drawing the chooser's activity history panel.

use super::*;

impl App {
    pub(in crate::ui) fn draw_history(&mut self, frame: &mut Frame, area: Rect, compact: bool) {
        let active = self.focus == Focus::History && self.interaction.is_none();
        let block = crate::dialog::quiet_panel(active, compact).title(if compact {
            " History ".to_owned()
        } else {
            format!(
                " Activity history  {}/{} · {} switch ",
                self.history_selected + usize::from(!self.history_rows.is_empty()),
                self.history_rows.len(),
                self.config.keys.label(Action::FocusHistory)
            )
        });
        self.history_area = block.inner(area);
        self.history_height = self.history_area.height as usize;
        self.keep_visible();
        frame.render_widget(block, area);
        let hints = self.jump_hints();
        let now = chrono::Utc::now().timestamp_millis();
        // Each row's marks: sandbox, shares, pinned, muted, kept, ephemeral. They fill one column as wide as
        // the most any shown row has, so ages and titles line up.
        let marks = |entry: &vendetta_protocol::history::Entry| {
            let conversation = self.conversation(entry);
            let mut marks = Vec::new();
            if let Some(sandbox) = self.sandbox(entry.pid) {
                marks.push(Span::styled(
                    format!("{} ", self.icons.get(Icon::Sandbox)),
                    SANDBOX,
                ));
                marks.extend(share_spans([sandbox], &self.icons));
            }
            if self.teams.order.agent_pinned(&conversation) {
                marks.push(Span::styled(
                    format!("{} ", self.icons.get(Icon::Pinned)),
                    PINNED,
                ));
            }
            if self.teams.muted.contains(&conversation) {
                marks.push(Span::styled(
                    format!("{} ", self.icons.get(Icon::Muted)),
                    MUTED,
                ));
            }
            if self.entry_in(entry, &self.teams.kept) {
                marks.push(Span::styled(
                    format!("{} ", self.icons.get(Icon::Kept)),
                    KEPT,
                ));
            }
            if self.entry_in(entry, &self.teams.ephemeral) {
                marks.push(Span::styled(
                    format!("{} ", self.icons.get(Icon::Ephemeral)),
                    EPHEMERAL,
                ));
            }
            if let Some(mark) = self.teams.declared.get(&conversation) {
                marks.push(Span::styled(
                    self.declared_badges(&mark.state, mark.reason.as_deref()),
                    MUTED,
                ));
            }
            marks
        };
        let muted_line = self.history_muted_line();
        if let Some(line) = muted_line {
            let rule = self.history_area.width.saturating_sub(9) as usize;
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" Muted ", Style::default().fg(MUTED)),
                    Span::styled("─".repeat(rule), Style::default().fg(FAINT)),
                ])),
                Rect::new(
                    self.history_area.x,
                    self.history_area.y + line as u16,
                    self.history_area.width,
                    1,
                ),
            );
        }
        let shown: Vec<usize> = self
            .history_rows
            .iter()
            .skip(self.history_offset)
            .take(self.history_height - usize::from(muted_line.is_some()))
            .copied()
            .collect();
        let marks_width = shown
            .iter()
            .map(|index| Line::from(marks(&self.history[*index])).width())
            .max()
            .unwrap_or(0);
        let unread = self
            .chats
            .as_ref()
            .map(|chats| chats.unread_by_chat())
            .unwrap_or_default();
        for (visible, index) in shown.iter().enumerate() {
            let row = self.history_offset + visible;
            let entry = &self.history[*index];
            let selected = active && row == self.history_selected;
            let style = if selected {
                Style::default().bg(SURFACE).fg(FG)
            } else {
                Style::default().fg(FG)
            };
            let line = visible + usize::from(muted_line.is_some_and(|line| visible >= line));
            let rect = Rect::new(
                self.history_area.x,
                self.history_area.y + line as u16,
                self.history_area.width,
                1,
            );
            let seconds = (now - entry.updated_ms).max(0) / 1000;
            let age = if entry.updated_ms <= 0 {
                String::new()
            } else if seconds < 60 {
                format!("{seconds}s")
            } else if seconds < 3600 {
                format!("{}m", seconds / 60)
            } else if seconds < 86400 {
                format!("{}h", seconds / 3600)
            } else {
                format!("{}d", seconds / 86400)
            };
            let detail = if entry.activity() == vendetta_protocol::history::Activity::Approval {
                entry
                    .detail
                    .strip_prefix("Permission: ")
                    .filter(|s| !s.is_empty())
                    .map(|tool| format!(" · {tool}"))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let marker = if selected {
                self.icons.get(Icon::Selected)
            } else {
                " "
            };
            let hint = if active {
                hints.label(row)
            } else {
                String::new()
            };
            let prefix = if compact {
                format!("{marker}{hint:>2} ")
            } else {
                format!("{marker} {hint:>2} ")
            };
            let sandbox = self.sandbox(entry.pid);
            let down = sandbox.filter(|_| !entry.exited).and_then(sandbox_state);
            let mut spans = vec![
                Span::styled(prefix, BLUE),
                match down {
                    Some(icon) => Span::styled(format!("{} ", self.icons.get(icon)), MUTED),
                    None => {
                        let key = self.conversation(entry);
                        let shown = self
                            .teams
                            .shown_of((!entry.exited).then_some(key.as_str()), entry.state);
                        Span::styled(format!("{} ", shown.icon(&self.icons)), shown.color())
                    }
                },
            ];
            let entry_marks = marks(entry);
            let pad = marks_width.saturating_sub(Line::from(entry_marks.clone()).width());
            spans.extend(entry_marks);
            spans.push(Span::raw(" ".repeat(pad)));
            let (place, name, mut tail) = self.history_parts(entry, compact);
            if let Some(deletes) = self.deletes_in(entry) {
                tail.push_str(&format!(" · {deletes}"));
            }
            if let Some(stale) = self.stale_for(entry) {
                tail.push_str(&format!(" · {stale}"));
            }
            if let Some(stopping) = self.stopping_for(entry) {
                tail.push_str(&format!(" · {stopping}"));
            }
            if let Some(update) = self.update_for(entry) {
                tail.push_str(&format!(" · {update}"));
            }
            if !compact {
                spans.push(Span::styled(format!("{age:>3} "), MUTED));
                tail.push_str(&detail);
            }
            // History lists every agent on its own, never beneath its manager.
            let conversation = self.conversation(entry);
            let unread = Some(self.chat_unread(&unread, &conversation))
                .filter(|count| *count > 0 && !entry.exited)
                .map(|count| {
                    Span::styled(
                        format!("  {count}"),
                        Style::default()
                            .fg(crate::dialog::MAUVE)
                            .add_modifier(ratatui::style::Modifier::BOLD),
                    )
                });
            let room = rect.width.saturating_sub(
                (Line::from(spans.clone()).width() + unread.as_ref().map_or(0, Span::width)) as u16,
            );
            let member = self.teams.member_tag(&conversation);
            spans.extend(self.tagged(
                (&clean(&place), &clean(&name), &clean(&tail)),
                self.teams.managers.contains(&conversation),
                member.as_deref(),
                usize::from(room),
                if down.is_some() {
                    Style::default().fg(MUTED)
                } else {
                    Style::default()
                },
            ));
            spans.extend(unread);
            frame.render_widget(Paragraph::new(Line::from(spans)).style(style), rect);
        }
        if self.history_rows.is_empty() && !self.reading {
            frame.render_widget(
                Paragraph::new(if compact {
                    "No activity"
                } else if self.history.is_empty() {
                    " No agent activity yet. It appears here."
                } else {
                    " No tracked activity matches. New agent activity appears here."
                })
                .style(Style::default().fg(MUTED))
                .wrap(Wrap { trim: true }),
                self.history_area,
            );
        }
    }
}
