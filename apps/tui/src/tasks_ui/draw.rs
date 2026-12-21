//! Rendering the tasks list, task details, week calendar timeline, editor, and help overlay.

use super::*;

/// Columns for the calendar's hour labels.
const TIME_GUTTER: u16 = 8;

struct TimelineSpan<'a> {
    days: &'a [NaiveDate],
    chosen: NaiveDate,
    selected: usize,
    now: DateTime<Utc>,
}

impl Screen {
    fn due_text(task: &Task, zone: Tz, now: DateTime<Utc>) -> (String, Color) {
        let today = now.with_timezone(&zone).date_naive();
        let mut text = if let Some(deadline) = &task.deadline {
            let when = deadline.describe(zone, today);
            if task.overdue(now) {
                return (format!("overdue · {when}"), RED);
            }
            (
                format!("due {when}"),
                if deadline.date(zone) == today {
                    YELLOW
                } else {
                    MUTED
                },
            )
        } else if let Some(start) = &task.scheduled {
            let when = start.describe(zone, today);
            if start.date(zone) < today {
                (format!("since {when}"), MUTED)
            } else {
                (format!("starts {when}"), MUTED)
            }
        } else {
            (String::new(), MUTED)
        };
        if task.snoozed(now) {
            text.0 = if text.0.is_empty() {
                "snoozed".into()
            } else {
                format!("snoozed · {}", text.0)
            };
        }
        text
    }

    fn task_line(
        task: &Task,
        done: bool,
        active: bool,
        width: usize,
        zone: Tz,
        now: DateTime<Utc>,
    ) -> Line<'static> {
        let (mark, mark_color) = if done {
            status_mark(Status::Done)
        } else {
            status_mark(task.status)
        };
        let (flag, flag_color) = priority_mark(task.priority);
        let (due, due_color) = if done {
            ("done".to_owned(), GREEN)
        } else {
            Self::due_text(task, zone, now)
        };
        let due_width = dialog::width(&due).min(width / 2);
        let title_width = width.saturating_sub(due_width + 7);
        let title = dialog::head(&dialog::one_line(&task.title), title_width);
        let pad = title_width.saturating_sub(dialog::width(&title));
        let line = Line::from(vec![
            Span::styled(if active { "▌" } else { " " }, Style::default().fg(BLUE)),
            Span::styled(format!("{mark} "), Style::default().fg(mark_color)),
            Span::styled(flag, Style::default().fg(flag_color)),
            Span::styled(
                title,
                Style::default()
                    .fg(if done || task.snoozed(now) { MUTED } else { FG })
                    .add_modifier(if done {
                        Modifier::CROSSED_OUT
                    } else {
                        Modifier::empty()
                    }),
            ),
            Span::raw(" ".repeat(pad + 1)),
            Span::styled(
                dialog::head(&due, due_width),
                Style::default().fg(due_color),
            ),
        ]);
        if active {
            line.style(Style::default().bg(SURFACE))
        } else {
            line
        }
    }

    fn details(task: &Task, list: &TaskList, now: DateTime<Utc>) -> Vec<Line<'static>> {
        let zone = list.zone;
        let today = now.with_timezone(&zone).date_naive();
        let (mark, color) = status_mark(task.status);
        let mut lines = vec![
            Line::styled(task.title.clone(), Style::default().fg(FG)),
            Line::from(vec![
                Span::styled(
                    format!("{mark} {}", task.status.label()),
                    Style::default().fg(color),
                ),
                Span::styled("  ·  ", Style::default().fg(MUTED)),
                Span::styled(
                    format!("{} priority", task.priority.label()),
                    Style::default().fg(priority_mark(task.priority).1),
                ),
            ]),
            Line::raw(""),
        ];
        let fact = |label: &str, value: String, color: Color| {
            dialog::fact(label, 9, Line::styled(value, Style::default().fg(color)))
        };
        if let Some(start) = &task.scheduled {
            lines.push(fact("Starts", start.describe(zone, today), FG));
        }
        if let Some(deadline) = &task.deadline {
            lines.push(fact(
                "Due",
                deadline.describe(zone, today),
                if task.overdue(now) { RED } else { FG },
            ));
        }
        if let Some(until) = task.snoozed_until.filter(|until| *until > now) {
            lines.push(fact(
                "Snoozed",
                format!(
                    "until {}",
                    HubTime::Moment(until, zone).describe(zone, today)
                ),
                MUTED,
            ));
        }
        if let Some(reminder) = task.next_reminder.filter(|at| *at > now) {
            lines.push(fact(
                "Reminder",
                HubTime::Moment(reminder, zone).describe(zone, today),
                FG,
            ));
        }
        lines.push(fact(
            "Projects",
            if task.projects.is_empty() {
                "personal".into()
            } else {
                task.projects
                    .iter()
                    .map(|p| list.name(p).to_owned())
                    .collect::<Vec<_>>()
                    .join(", ")
            },
            FG,
        ));
        if !task.details.is_empty() {
            lines.push(Line::raw(""));
            lines.push(dialog::heading("Notes"));
            lines.extend(
                task.details
                    .lines()
                    .map(|line| Line::styled(line.to_owned(), Style::default().fg(FG))),
            );
        }
        lines
    }

    fn draw_list(&self, frame: &mut Frame, area: Rect, list: &TaskList, now: DateTime<Utc>) {
        let wide = area.width >= 100;
        let panes = if wide {
            Layout::horizontal([Constraint::Percentage(58), Constraint::Min(1)]).split(area)
        } else {
            Layout::vertical([Constraint::Min(1), Constraint::Length(0)]).split(area)
        };
        let current = self.current(list).map(|(task, _)| task.id.clone());
        let width = usize::from(panes[0].width);
        let mut lines = Vec::new();
        let mut selected_line = 0;
        let mut add = |lines: &mut Vec<Line<'static>>, task: &Task, done: bool| {
            let active = current.as_ref() == Some(&task.id);
            if active {
                selected_line = lines.len();
            }
            lines.push(Self::task_line(task, done, active, width, list.zone, now));
        };
        for (index, (project, tasks)) in list.grouped(now).into_iter().enumerate() {
            if index > 0 {
                lines.push(Line::raw(""));
            }
            lines.push(dialog::heading(match project {
                Some(project) => list.name(project),
                None => "Personal",
            }));
            for task in tasks {
                add(&mut lines, task, false);
            }
        }
        if !self.finished.is_empty() {
            lines.push(Line::raw(""));
            lines.push(dialog::heading("Done just now"));
            for task in &self.finished {
                add(&mut lines, task, true);
            }
        }
        if lines.is_empty() {
            lines.push(Line::styled("Nothing to do.", Style::default().fg(MUTED)));
            lines.push(Line::styled("n adds a task.", Style::default().fg(MUTED)));
        }
        let height = usize::from(panes[0].height).max(1);
        let offset = selected_line.saturating_sub(height.saturating_sub(2));
        frame.render_widget(
            Paragraph::new(lines).scroll((offset.min(u16::MAX as usize) as u16, 0)),
            panes[0],
        );
        if wide && let Some((task, _)) = self.current(list) {
            let block = Block::default()
                .borders(Borders::LEFT)
                .border_set(crate::dialog::BLANK);
            let inner = block.inner(panes[1]);
            frame.render_widget(block, panes[1]);
            let inner = Rect::new(
                inner.x + 2,
                inner.y,
                inner.width.saturating_sub(2),
                inner.height,
            );
            frame.render_widget(
                Paragraph::new(Self::details(task, list, now)).wrap(Wrap { trim: false }),
                inner,
            );
        }
    }

    fn entry_line(entry: &Entry, zone: Tz, width: usize, active: bool) -> Line<'static> {
        // Deadlines are flagged; passed ones are red.
        let (mark, color) = match (entry.kind, entry.late) {
            (EntryKind::Deadline, true) => ("⚑ ", RED),
            (EntryKind::Deadline, false) => ("⚑ ", YELLOW),
            _ if entry.time.is_some() => ("", BLUE),
            _ => ("• ", MUTED),
        };
        let time = entry
            .time
            .map(|at| format!("{} ", at.with_timezone(&zone).format("%H:%M")))
            .unwrap_or_default();
        let used = dialog::width(mark) + dialog::width(&time) + 1;
        let line = Line::from(vec![
            Span::styled(if active { "▌" } else { " " }, Style::default().fg(BLUE)),
            Span::styled(mark, Style::default().fg(color)),
            Span::styled(time, Style::default().fg(BLUE)),
            Span::styled(
                dialog::head(
                    &dialog::one_line(&entry.task.title),
                    width.saturating_sub(used),
                ),
                Style::default().fg(FG),
            ),
        ]);
        if active {
            line.style(Style::default().bg(SURFACE))
        } else {
            line
        }
    }

    fn draw_week(&self, frame: &mut Frame, area: Rect, list: &TaskList, now: DateTime<Utc>) {
        let zone = list.zone;
        let today = now.with_timezone(&zone).date_naive();
        let day = self.day(list);
        let monday = day - Duration::days(i64::from(day.weekday().num_days_from_monday()));
        let week: Vec<NaiveDate> = (0..7).map(|i| monday + Duration::days(i)).collect();
        let selected = self
            .entry
            .min(list.agenda(day, now).len().saturating_sub(1));
        let areas = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(2),
        ])
        .split(area);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(monday.format("%B %Y").to_string(), Style::default().fg(FG)),
                Span::styled(
                    format!(
                        "  ·  week of {}  ·  {}",
                        monday.format("%-d %b"),
                        zone.name()
                    ),
                    Style::default().fg(MUTED),
                ),
            ])),
            areas[0],
        );
        // Wide terminals show the week; narrow ones a day strip and the chosen day.
        if areas[1].width >= TIME_GUTTER + 7 * 16 {
            self.draw_timeline(
                frame,
                areas[1],
                list,
                TimelineSpan {
                    days: &week,
                    chosen: day,
                    selected,
                    now,
                },
            );
        } else {
            let mut strip = Vec::new();
            for date in &week {
                let count = list.agenda(*date, now).len();
                let chosen = *date == day;
                let style = Style::default()
                    .fg(if *date == today {
                        BLUE
                    } else if chosen {
                        FG
                    } else {
                        MUTED
                    })
                    .bg(if chosen { SURFACE } else { Color::Reset });
                strip.push(Span::styled(
                    format!(
                        " {} {} {}",
                        &date.format("%a").to_string()[..2],
                        date.format("%-d"),
                        "•".repeat(count.min(3))
                    ),
                    style,
                ));
                strip.push(Span::raw(" "));
            }
            let rows =
                Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).split(areas[1]);
            frame.render_widget(Paragraph::new(Line::from(strip)), rows[0]);
            self.draw_timeline(
                frame,
                rows[1],
                list,
                TimelineSpan {
                    days: &[day],
                    chosen: day,
                    selected,
                    now,
                },
            );
        }
        if let Some((task, _)) = self.current(list) {
            let (due, color) = Self::due_text(task, zone, now);
            let mut spans = vec![Span::styled(
                dialog::one_line(&task.title).into_owned(),
                Style::default().fg(FG),
            )];
            if !due.is_empty() {
                spans.push(Span::styled(format!("  {due}"), Style::default().fg(color)));
            }
            if let Some(project) = task.projects.first() {
                spans.push(Span::styled(
                    format!("  · {}", list.name(project)),
                    Style::default().fg(MUTED),
                ));
            }
            frame.render_widget(
                Paragraph::new(Line::from(spans)).wrap(Wrap { trim: true }),
                areas[2],
            );
        }
    }

    /// Day columns: a heading, the all-day entries, then one row per hour.
    fn draw_timeline(
        &self,
        frame: &mut Frame,
        area: Rect,
        list: &TaskList,
        span: TimelineSpan<'_>,
    ) {
        let TimelineSpan {
            days,
            chosen,
            selected,
            now,
        } = span;
        use chrono::Timelike;
        let zone = list.zone;
        let local_now = now.with_timezone(&zone);
        let today = local_now.date_naive();
        let agendas: Vec<Vec<Entry>> = days.iter().map(|day| list.agenda(*day, now)).collect();
        let hour = |entry: &Entry| entry.time.map(|at| at.with_timezone(&zone).hour());
        let untimed = agendas
            .iter()
            .map(|entries| entries.iter().filter(|e| hour(e).is_none()).count())
            .max()
            .unwrap_or(0);
        let all_day = untimed.min(6);
        // Working hours, widened to every timed entry and the current hour.
        let mut first = 8;
        let mut last = 20;
        for entry in agendas.iter().flatten() {
            if let Some(h) = hour(entry) {
                first = first.min(h);
                last = last.max(h);
            }
        }
        if days.contains(&today) {
            first = first.min(local_now.hour());
            last = last.max(local_now.hour());
        }
        let used = 2 + all_day + usize::from(all_day > 0);
        let rows = usize::from(area.height).saturating_sub(used).max(1);
        // Spare rows show more of the day, earlier and later in turn.
        while ((last - first + 1) as usize) < rows && (first > 0 || last < 23) {
            if last < 23 {
                last += 1;
            }
            if ((last - first + 1) as usize) < rows && first > 0 {
                first -= 1;
            }
        }
        if (last - first + 1) as usize > rows {
            // Keep the selection, or else the current hour, in view.
            let focus = agendas[days.iter().position(|d| *d == chosen).unwrap_or(0)]
                .get(selected)
                .and_then(hour)
                .or_else(|| days.contains(&today).then(|| local_now.hour()))
                .unwrap_or(first);
            let span = rows as u32;
            first = focus.saturating_sub(span / 2).clamp(first, last + 1 - span);
            last = first + span - 1;
        }
        let gutter = Rect::new(area.x, area.y, TIME_GUTTER, area.height);
        let mut gutter_lines = vec![Line::raw(""), Line::raw("")];
        if all_day > 0 {
            gutter_lines.push(Line::styled("all day", Style::default().fg(MUTED)));
            gutter_lines.extend((1..=all_day).map(|_| Line::raw("")));
        }
        for h in first..=last {
            let current = days.contains(&today) && h == local_now.hour();
            gutter_lines.push(Line::styled(
                format!("{}{h:02}:00", if current { "▸" } else { " " }),
                Style::default().fg(if current { BLUE } else { MUTED }),
            ));
        }
        frame.render_widget(Paragraph::new(gutter_lines), gutter);
        let body = Rect::new(
            area.x + TIME_GUTTER,
            area.y,
            area.width.saturating_sub(TIME_GUTTER),
            area.height,
        );
        let columns = Layout::horizontal(vec![Constraint::Ratio(1, days.len() as u32); days.len()])
            .split(body);
        for ((column, date), entries) in columns.iter().zip(days).zip(&agendas) {
            let is_today = *date == today;
            let picked = *date == chosen;
            let width = usize::from(column.width.saturating_sub(1));
            let active = |index: usize| picked && index == selected;
            let mut lines = vec![
                Line::styled(
                    format!(
                        "{} {}{}",
                        date.format("%a"),
                        date.format("%-d"),
                        if is_today { " •" } else { "" }
                    ),
                    Style::default().fg(if is_today {
                        BLUE
                    } else if picked {
                        FG
                    } else {
                        MUTED
                    }),
                ),
                Line::raw(""),
            ];
            if all_day > 0 {
                let whole: Vec<_> = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| hour(e).is_none())
                    .collect();
                for (shown, (index, entry)) in whole.iter().enumerate().take(all_day) {
                    if shown + 1 == all_day && whole.len() > all_day {
                        lines.push(Line::styled(
                            format!(" +{} more", whole.len() - shown),
                            Style::default().fg(MUTED),
                        ));
                    } else {
                        lines.push(Self::entry_line(entry, zone, width, active(*index)));
                    }
                }
                lines.extend((whole.len().min(all_day)..all_day).map(|_| Line::raw("")));
                lines.push(Line::styled(
                    "─".repeat(width),
                    Style::default().fg(SURFACE),
                ));
            }
            for h in first..=last {
                let here: Vec<_> = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| hour(e) == Some(h))
                    .collect();
                let shown = here
                    .iter()
                    .find(|(index, _)| active(*index))
                    .or_else(|| here.first());
                lines.push(match shown {
                    Some((index, entry)) => {
                        let mut line = Self::entry_line(
                            entry,
                            zone,
                            width.saturating_sub(if here.len() > 1 { 3 } else { 0 }),
                            active(*index),
                        );
                        if here.len() > 1 {
                            line.spans.push(Span::styled(
                                format!(" +{}", here.len() - 1),
                                Style::default().fg(MUTED),
                            ));
                        }
                        line
                    }
                    None if is_today && h == local_now.hour() => {
                        Line::styled("┄".repeat(width), Style::default().fg(BLUE))
                    }
                    None => Line::raw(""),
                });
            }
            let style = if picked {
                Style::default().bg(crate::dialog::RAISED)
            } else {
                Style::default()
            };
            frame.render_widget(
                Paragraph::new(lines).style(style),
                Rect::new(
                    column.x,
                    column.y,
                    column.width.saturating_sub(1),
                    column.height,
                ),
            );
        }
    }

    fn draw_editor(&self, frame: &mut Frame, keys: &Keys, editor: &Editor, zone: Tz) {
        let priority = editor.priority.label();
        let status = editor.status.label();
        let fields = [
            dialog::Field::text(LABELS[0], &editor.title),
            dialog::Field::text(LABELS[1], &editor.notes),
            dialog::Field::text(LABELS[2], &editor.starts),
            dialog::Field::text(LABELS[3], &editor.due),
            dialog::Field::choice(LABELS[4], priority),
            dialog::Field::choice(LABELS[5], status),
            dialog::Field::text(LABELS[6], &editor.projects),
        ];
        let today = today(zone);
        let guide: Vec<Line> = match editor.selected {
            2 | 3 => {
                let reading = match editor.when(editor.selected, zone) {
                    Ok(Some(time)) => Line::styled(
                        match &time {
                            HubTime::Day(..) => format!("{}, all day", time.describe(zone, today)),
                            HubTime::Moment(..) => time.describe(zone, today),
                        },
                        Style::default().fg(GREEN),
                    ),
                    Ok(None) => Line::styled("No date", Style::default().fg(MUTED)),
                    Err(error) => Line::styled(error, Style::default().fg(YELLOW)),
                };
                vec![
                    reading,
                    Line::styled(
                        format!(
                            "today, tomorrow, fri, +3d, +2w, 2026-11-02 or 11-02, with an optional 14:30. Times are in {}.",
                            zone.name()
                        ),
                        Style::default().fg(MUTED),
                    ),
                ]
            }
            1 => vec![Line::styled(
                "Paste keeps line breaks.",
                Style::default().fg(MUTED),
            )],
            6 => vec![Line::styled(
                "Vendetta project names, separated by commas; none keeps it personal.",
                Style::default().fg(MUTED),
            )],
            _ => Vec::new(),
        };
        let screen = frame.area();
        let width = dialog::width_for(screen.width, 84);
        let columns = width.saturating_sub(4);
        let guide = Paragraph::new(guide).wrap(Wrap { trim: false });
        let guide_height = guide.line_count(columns) as u16;
        let notes = Paragraph::new(editor.notes.clone())
            .style(Style::default().fg(FG))
            .wrap(Wrap { trim: false });
        let notes_height = if editor.notes.contains('\n') {
            (notes.line_count(columns.saturating_sub(2)) as u16).min(6) + 2
        } else {
            0
        };
        let message =
            (!self.message.is_empty() && (self.failed || self.pending.is_some())).then(|| {
                dialog::status(
                    &self.message,
                    if self.failed {
                        dialog::Tone::Bad
                    } else {
                        dialog::Tone::Info
                    },
                )
            });
        let message_height = message.as_ref().map_or(0, |m| m.line_count(columns) as u16);
        let height = 7
            + notes_height
            + 1
            + guide_height
            + if message_height > 0 {
                message_height + 1
            } else {
                0
            }
            + 2
            + 2;
        let title = if editor.task.is_some() {
            "Edit task"
        } else {
            "New task"
        };
        let inner = dialog::modal(frame, title, width, height);
        let areas = Layout::vertical([
            Constraint::Length(7),
            Constraint::Length(notes_height),
            Constraint::Length(1),
            Constraint::Length(guide_height),
            Constraint::Length(if message_height > 0 {
                message_height + 1
            } else {
                0
            }),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(inner);
        frame.render_widget(
            Paragraph::new(dialog::fields(
                &fields,
                Some(editor.selected),
                self.pending.is_none(),
                areas[0].width,
            )),
            areas[0],
        );
        if notes_height > 0 {
            let block =
                crate::dialog::plain_box(Line::styled(" Notes ", Style::default().fg(MUTED)));
            let inner = block.inner(areas[1]);
            frame.render_widget(block, areas[1]);
            let total = notes.line_count(inner.width) as u16;
            frame.render_widget(notes.scroll((total.saturating_sub(inner.height), 0)), inner);
        }
        frame.render_widget(guide, areas[3]);
        if let Some(message) = message {
            frame.render_widget(
                message,
                Rect::new(areas[4].x, areas[4].y + 1, areas[4].width, message_height),
            );
        }
        let mut hints = vec![
            (keys.label(Action::Confirm), "save"),
            (keys.label(Action::NextProject), "next field"),
        ];
        if matches!(editor.selected, 4 | 5) {
            hints.push((keys.pair(Action::Collapse, Action::Expand), "change"));
        }
        hints.push((keys.label(Action::Cancel), "back"));
        frame.render_widget(Paragraph::new(dialog::hints(&hints)), areas[6]);
    }

    pub(crate) fn draw(&self, frame: &mut Frame, keys: &Keys, hub: &Hub) {
        let area = frame.area();
        let now = Utc::now();
        let title = match hub.list() {
            Some(list) => {
                let open = list.tasks.iter().filter(|t| t.active()).count();
                let late = list
                    .tasks
                    .iter()
                    .filter(|t| t.active() && t.overdue(now))
                    .count();
                let mut title = format!("Tasks · {open} open");
                if late > 0 {
                    title.push_str(&format!(" · {late} overdue"));
                }
                if list.pending > 0 {
                    title.push_str(&format!(
                        " · {} capture{} waiting for the Master",
                        list.pending,
                        if list.pending == 1 { "" } else { "s" }
                    ));
                }
                title
            }
            None => "Tasks".into(),
        };
        let inner = dialog::modal(frame, &title, area.width, area.height);
        let regions = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);
        let tab = |name: &str, on: bool| {
            Span::styled(
                format!(" {name} "),
                if on {
                    Style::default().fg(FG).bg(SURFACE)
                } else {
                    Style::default().fg(MUTED)
                },
            )
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                tab("List", self.view == View::List),
                Span::raw(" "),
                tab("Week", self.view == View::Week),
                Span::styled(
                    format!("   {} switches", keys.label(Action::NextProject)),
                    Style::default().fg(MUTED),
                ),
            ])),
            regions[0],
        );
        let Some(list) = hub.list() else {
            let (text, tone) = match hub {
                Hub::Failed(error) => (format!("Personal tasks are unavailable: {error}"), dialog::Tone::Bad),
                _ => (
                    "Tasks need a plugin that serves them, such as personal-hub, and the chooser on the worker's tmux server.".to_owned(),
                    dialog::Tone::Info,
                ),
            };
            frame.render_widget(dialog::status(&text, tone), regions[1]);
            frame.render_widget(
                Paragraph::new(dialog::action_hints(keys, &[(Action::Cancel, "close")])),
                regions[3],
            );
            return;
        };
        match self.view {
            View::List => self.draw_list(frame, regions[1], list, now),
            View::Week => self.draw_week(frame, regions[1], list, now),
        }
        if !self.message.is_empty() && !matches!(self.page, Page::Edit(_)) {
            frame.render_widget(
                dialog::status(
                    &self.message,
                    if self.failed {
                        dialog::Tone::Bad
                    } else if self.pending.is_some() {
                        dialog::Tone::Info
                    } else {
                        dialog::Tone::Good
                    },
                ),
                regions[2],
            );
        }
        let current = self.current(list);
        let actions = self.actions(current);
        let letters: Vec<(String, String)> = actions
            .iter()
            .map(|item| {
                (
                    item.key.to_string(),
                    item.label.trim_end_matches('…').to_lowercase(),
                )
            })
            .collect();
        let letters: Vec<_> = letters
            .into_iter()
            .filter(|(key, _)| matches!(key.as_str(), "o" | "d" | "e" | "s" | "n" | "t"))
            .collect();
        let mut hints = vec![(keys.label(Action::Confirm), "all actions")];
        if self.view == View::Week {
            hints.push((keys.pair(Action::Collapse, Action::Expand), "day"));
        }
        hints.extend(letters.iter().map(|(k, l)| (k.clone(), l.as_str())));
        hints.push((keys.label(Action::Help), "keys"));
        hints.push((keys.label(Action::Cancel), "close"));
        frame.render_widget(Paragraph::new(dialog::hints(&hints)), regions[3]);
        match &self.page {
            Page::Main => {}
            Page::Menu(menu) => menu.draw(frame, keys),
            Page::Edit(editor) => self.draw_editor(frame, keys, editor, list.zone),
        }
        if self.help {
            self.draw_help(frame, keys, list);
        }
    }

    /// `?`: the keys of the view showing, and the selected task's letters.
    fn draw_help(&self, frame: &mut Frame, keys: &Keys, list: &TaskList) {
        let week = self.view == View::Week;
        let mut rows: Vec<(String, String)> = if week {
            vec![
                (
                    keys.pair(Action::Up, Action::Down),
                    "The day's entries".into(),
                ),
                (
                    keys.pair(Action::Collapse, Action::Expand),
                    "The day before / after".into(),
                ),
                (
                    keys.pair(Action::PageUp, Action::PageDown),
                    "A week back / on".into(),
                ),
                (keys.label(Action::First), "Today".into()),
                (keys.label(Action::Last), "The day's last entry".into()),
            ]
        } else {
            vec![
                (keys.pair(Action::Up, Action::Down), "Move".into()),
                (
                    keys.pair(Action::PageUp, Action::PageDown),
                    "Move by ten".into(),
                ),
                (
                    keys.pair(Action::First, Action::Last),
                    "First / last task".into(),
                ),
            ]
        };
        rows.push((
            keys.pair(Action::NextProject, Action::PreviousProject),
            if week {
                "The list"
            } else {
                "The week calendar"
            }
            .into(),
        ));
        rows.push((
            keys.label(Action::Confirm),
            "All of the task's actions".into(),
        ));
        let current = self.current(list);
        rows.extend(
            self.actions(current)
                .iter()
                .map(|item| (item.key.to_string(), item.label.clone())),
        );
        rows.push((keys.label(Action::Help), "Keys / return".into()));
        rows.push((keys.label(Action::Cancel), "Close".into()));
        dialog::keys_overlay(frame, "Task keys", &rows, "");
    }
}
