//! The By state view: the agents grouped by what they need from the owner.
//! Beside it, peeking at an agent's question or approval and answering it in
//! place, and approving the tagged agents together.

use super::chats::waiting_state;
use super::*;
use crate::chat::ChatView;
use crate::dialog::SURFACE;
use crossterm::event::KeyEvent;
use vendetta_kit::models::AgentState;
use vendetta_protocol::Answer;
use vendetta_protocol::rpc::agents::ListAgents;
use vendetta_protocol::rpc::conversation::{
    AnswerAgentApproval, AnswerAgentQuestion, ReadAgentApproval, ReadAgentQuestion,
};

/// The groups of the By state view, in the order they list. The wording and
/// order live here alone, so the kit's grouping can replace them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    Master,
    NeedsYou,
    Review,
    Working,
    Ready,
    Snoozed,
    Settled,
}

impl Group {
    pub(super) const ORDER: [Group; 7] = [
        Group::Master,
        Group::NeedsYou,
        Group::Review,
        Group::Working,
        Group::Ready,
        Group::Snoozed,
        Group::Settled,
    ];

    fn title(self) -> &'static str {
        match self {
            Group::Master => "Master",
            Group::NeedsYou => "Needs you",
            Group::Review => "Review",
            Group::Working => "Working",
            Group::Ready => "Ready",
            Group::Snoozed => "Snoozed",
            Group::Settled => "Settled",
        }
    }

    /// Where an agent in `state` with `unread` replies lists.
    fn of(state: AgentState, unread: usize, master: bool) -> Self {
        if master {
            Group::Master
        } else if state.needs_attention() {
            Group::NeedsYou
        } else if state.working() {
            Group::Working
        } else if unread > 0 {
            Group::Review
        } else {
            Group::Ready
        }
    }
}

/// One agent in the By state view.
#[derive(Clone)]
pub(super) struct Entry {
    /// `p{pane}` or `u{unplaced}`, as the waiting order names agents.
    pub(super) id: String,
    pub(super) group: Group,
    title: String,
    project: String,
    shown: Shown,
    detail: String,
    since_ms: i64,
}

/// The By state view's own state.
#[derive(Default)]
pub(super) struct StateView {
    /// The selected entry's id.
    pub(super) selected: String,
    scroll: usize,
}

/// A live agent, by what the worker lists it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Who {
    provider: String,
    pid: u32,
    session_id: String,
    /// A sandbox's, another worker's or a shared agent's: the worker lists it by this, with no PID.
    process_key: Option<String>,
    title: String,
}

/// What a peeked agent can be answered with.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Answers {
    Question {
        question: String,
        item: String,
        options: Vec<String>,
    },
    Approval {
        approval: String,
    },
    /// More than a single pick: its terminal or chat answers it.
    Elsewhere,
}

/// An agent's open question or approval, read in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Peek {
    who: Who,
    handle: String,
    lines: Vec<String>,
    answers: Answers,
}

/// An approval the owner is asked to allow with others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pending {
    who: Who,
    handle: String,
    approval: String,
    tool: String,
    command: String,
}

/// The first line of what an approval runs, as its dialog shows it.
fn command_of(approval: &vendetta_protocol::relayed::Approval) -> String {
    ["command", "file_path", "path", "url"]
        .iter()
        .find_map(|key| {
            approval
                .full
                .get(*key)
                .or_else(|| approval.input.get(*key))
                .filter(|value| !value.is_empty())
        })
        .or_else(|| approval.input.values().next())
        .and_then(|value| value.lines().next())
        .unwrap_or_default()
        .to_owned()
}

fn age(since_ms: i64, now: i64) -> String {
    if since_ms <= 0 {
        return String::new();
    }
    let seconds = (now - since_ms).max(0) / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

impl App {
    /// Every live agent, grouped and ordered: those that need the owner by
    /// the longest wait, the rest by the latest activity.
    pub(super) fn state_entries(&self) -> Vec<Entry> {
        let unread = self
            .chats
            .as_ref()
            .map(ChatView::unread_by_conversation)
            .unwrap_or_default();
        let entry = |id: String, agent: &Agent, project: String, master: bool| {
            let key =
                self.teams.key(agent).map(str::to_owned).unwrap_or_else(|| {
                    live_key(agent.provider.as_str(), agent.pid, &agent.session_id)
                });
            let state = waiting_state(agent);
            let unread = if self.teams.muted.contains(&key) {
                0
            } else {
                self.chat_unread(&unread, &key)
            };
            let title = if agent.title.is_empty() {
                crate::harnesses::name(agent.provider.as_str())
            } else {
                agent.title.clone()
            };
            Entry {
                id,
                group: Group::of(state, unread, master),
                title: title.split_whitespace().collect::<Vec<_>>().join(" "),
                project,
                shown: self.teams.shown(agent),
                detail: agent
                    .detail
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                since_ms: agent.updated_ms,
            }
        };
        let mut entries: Vec<Entry> = self
            .panes
            .iter()
            .enumerate()
            .filter(|(_, pane)| !pane.dead)
            .filter_map(|(i, pane)| {
                let agent = pane.agents.first()?;
                Some(entry(
                    format!("p{i}"),
                    agent,
                    self.pane_project(pane).to_owned(),
                    self.master_pane(pane),
                ))
            })
            .collect();
        entries.extend(self.unplaced.iter().enumerate().map(|(i, agent)| {
            entry(
                format!("u{i}"),
                agent,
                self.unplaced_project(agent),
                self.is_master(agent),
            )
        }));
        entries.sort_by_key(|entry| {
            let order = Group::ORDER
                .iter()
                .position(|group| *group == entry.group)
                .unwrap_or_default();
            // The longest wait first among those needing the owner.
            let recency = if entry.group == Group::NeedsYou {
                entry.since_ms
            } else {
                -entry.since_ms
            };
            (order, recency)
        });
        entries
    }

    /// The live agent an entry id names.
    fn live_agent(&self, id: &str) -> Option<&Agent> {
        let (kind, index) = id.split_at(1);
        let index: usize = index.parse().ok()?;
        match kind {
            "p" => self.panes.get(index)?.agents.first(),
            _ => self.unplaced.get(index),
        }
    }

    /// The row an entry's agent has in the tree, which `t` tags.
    fn entry_row(&self, id: &str) -> Option<usize> {
        let (kind, index) = id.split_at(1);
        let index: usize = index.parse().ok()?;
        self.rows.iter().position(|row| {
            row.kind != Kind::Session
                && if kind == "p" {
                    row.pane == Some(index)
                } else {
                    row.agents.contains(&index)
                }
        })
    }

    pub(super) fn open_states(&mut self) {
        let selected = self
            .state_entries()
            .into_iter()
            .next()
            .map(|entry| entry.id)
            .unwrap_or_default();
        self.by_state = Some(StateView {
            selected,
            scroll: 0,
        });
    }

    /// The By state view's keys: the list's own, then the actions it shares
    /// with the tree. `Some` ends the chooser or leaves for the native one.
    pub(super) fn states_key(&mut self, key: KeyEvent, terminals: &Terminals) -> Option<Flow> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        let action = self.config.keys.action(key);
        self.error.clear();
        self.notice.clear();
        let entries = self.state_entries();
        let at = self
            .by_state
            .as_ref()
            .and_then(|view| entries.iter().position(|entry| entry.id == view.selected))
            .unwrap_or(0);
        let go = |app: &mut Self, to: usize| {
            if let (Some(view), Some(entry)) = (app.by_state.as_mut(), entries.get(to)) {
                view.selected = entry.id.clone();
            }
        };
        let last = entries.len().saturating_sub(1);
        match action {
            Some(Action::Down) => go(self, (at + 1).min(last)),
            Some(Action::Up) => go(self, at.saturating_sub(1)),
            Some(Action::PageDown) => go(self, (at + 10).min(last)),
            Some(Action::PageUp) => go(self, at.saturating_sub(10)),
            Some(Action::First) => go(self, 0),
            Some(Action::Last) => go(self, last),
            Some(Action::NextProject) => go(self, self.next_group(&entries, at, true)),
            Some(Action::PreviousProject) => go(self, self.next_group(&entries, at, false)),
            Some(Action::Cancel | Action::Quit | Action::ByState) => self.by_state = None,
            Some(Action::Help) => self.mode = Mode::Help,
            Some(Action::Tag) => {
                let mut row = entries.get(at).and_then(|entry| self.entry_row(&entry.id));
                // A collapsed branch opens to show the agent.
                if row.is_none()
                    && let Some(entry) = entries.get(at)
                    && self.select_entry(&entry.id.clone())
                {
                    row = self.entry_row(&entry.id);
                }
                match row {
                    Some(row) => {
                        let key = self.rows[row].key.clone();
                        if !self.tags.remove(&key) {
                            self.tags.insert(key);
                        }
                    }
                    None => {
                        self.error = "It is not in the tree; clear the filters to tag it.".into()
                    }
                }
            }
            Some(Action::ClearTags) => self.tags.clear(),
            Some(Action::Peek) | Some(Action::ToggleBranch) => {
                if let Some(entry) = entries.get(at) {
                    self.peek_agent(&entry.id, terminals.socket());
                }
            }
            Some(Action::ApproveTagged) => self.approve_mode(terminals.socket()),
            Some(Action::Confirm) => {
                if let Some(entry) = entries.get(at) {
                    self.focus = Focus::Tree;
                    let id = entry.id.clone();
                    if !self.select_entry(&id) {
                        self.error =
                            "It is hidden by the tree's search or filters; clear them to open it."
                                .into();
                        return None;
                    }
                    if self.enter_opens_chat() {
                        self.by_state = None;
                        self.open_chat_panel();
                    } else if let Some(target) = self.open_selected(terminals) {
                        return Some(Flow::Exit(Some(target)));
                    }
                }
            }
            Some(Action::Native) => return Some(Flow::Native),
            _ => {}
        }
        None
    }

    /// The index of the first entry of the next (previous) group.
    fn next_group(&self, entries: &[Entry], at: usize, forward: bool) -> usize {
        let Some(current) = entries.get(at) else {
            return 0;
        };
        let first = |group: Group| entries.iter().position(|entry| entry.group == group);
        let groups: Vec<Group> = Group::ORDER
            .into_iter()
            .filter(|group| entries.iter().any(|entry| entry.group == *group))
            .collect();
        let Some(position) = groups.iter().position(|group| *group == current.group) else {
            return at;
        };
        let to = if forward {
            (position + 1) % groups.len()
        } else {
            (position + groups.len() - 1) % groups.len()
        };
        first(groups[to]).unwrap_or(at)
    }

    /// Selects the tree row of the agent an entry id names.
    fn select_entry(&mut self, id: &str) -> bool {
        let (kind, index) = id.split_at(1);
        let Ok(index) = index.parse::<usize>() else {
            return false;
        };
        if kind == "p" {
            return self.reveal(index);
        }
        let Some(agent) = self.unplaced.get(index) else {
            return false;
        };
        let project = self.unplaced_project(agent);
        self.expanded.insert(project, true);
        self.rebuild();
        match self.rows.iter().position(|row| row.agents.contains(&index)) {
            Some(row) => {
                self.selected = row;
                self.keep_visible();
                true
            }
            None => false,
        }
    }

    pub(super) fn draw_states(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let entries = self.state_entries();
        let at = self
            .by_state
            .as_ref()
            .and_then(|view| entries.iter().position(|entry| entry.id == view.selected))
            .unwrap_or(0);
        let [head, list, status, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let needs = entries
            .iter()
            .filter(|entry| entry.group == Group::NeedsYou)
            .count();
        let mut title = vec![Span::styled(" By state", Style::default().fg(FG))];
        title.push(Span::styled(
            if needs == 0 {
                "  nothing needs you".to_owned()
            } else {
                format!("  {needs} need you")
            },
            Style::default().fg(if needs == 0 { MUTED } else { YELLOW }),
        ));
        frame.render_widget(Paragraph::new(Line::from(title)), head);
        let now = chrono::Utc::now().timestamp_millis();
        let width = usize::from(list.width);
        let muted = Style::default().fg(MUTED);
        // Each entry takes two lines; a group's header leads its first.
        let mut lines: Vec<Line> = Vec::new();
        let mut span = (0, 0);
        let mut group = None;
        for (index, entry) in entries.iter().enumerate() {
            if group != Some(entry.group) {
                group = Some(entry.group);
                let count = entries
                    .iter()
                    .filter(|other| other.group == entry.group)
                    .count();
                lines.push(Line::from(vec![
                    Span::styled(
                        entry.group.title().to_uppercase(),
                        Style::default().fg(SECTION),
                    ),
                    Span::styled(format!(" {count}"), muted),
                ]));
            }
            let selected = index == at;
            let tagged = self
                .entry_row(&entry.id)
                .is_some_and(|row| self.tags.contains(&self.rows[row].key));
            let mark = format!(
                "{}{} ",
                if tagged { "+" } else { " " },
                entry.shown.icon(&self.icons)
            );
            let right = age(entry.since_ms, now);
            let room = width
                .saturating_sub(crate::dialog::width(&mark) + crate::dialog::width(&right) + 3);
            let name = crate::dialog::head(&entry.title, room);
            let gap = room.saturating_sub(crate::dialog::width(&name));
            let first = Line::from(vec![
                Span::styled(mark, Style::default().fg(entry.shown.color())),
                Span::styled(name, Style::default().fg(FG)),
                Span::raw(" ".repeat(gap + 3)),
                Span::styled(right, muted),
            ]);
            // The project in faint ink leads the second line, a separator only between two words.
            let project = crate::dialog::head(&entry.project, width.saturating_sub(6));
            let project = format!("    {project}");
            let rest = match (entry.project.is_empty(), entry.detail.is_empty()) {
                (false, false) => format!(" · {}", entry.detail),
                (true, false) => entry.detail.clone(),
                _ => String::new(),
            };
            let rest =
                crate::dialog::head(&rest, width.saturating_sub(crate::dialog::width(&project)));
            let pad =
                width.saturating_sub(crate::dialog::width(&project) + crate::dialog::width(&rest));
            let second = Line::from(vec![
                Span::styled(project, Style::default().fg(FAINT)),
                Span::styled(rest, muted),
                Span::raw(" ".repeat(pad)),
            ]);
            if selected {
                span = (lines.len(), lines.len() + 1);
            }
            lines.push(if selected {
                first.style(Style::default().bg(SURFACE))
            } else {
                first
            });
            lines.push(if selected {
                second.style(Style::default().bg(SURFACE))
            } else {
                second
            });
        }
        if entries.is_empty() {
            lines.push(Line::styled("  No agents are running.", muted));
        }
        let height = usize::from(list.height);
        if let Some(view) = self.by_state.as_mut() {
            // A group's header stays with its first entry in view.
            let lead = if span.0 > 0 && lines[span.0 - 1].spans.len() == 2 {
                span.0 - 1
            } else {
                span.0
            };
            if lead < view.scroll {
                view.scroll = lead;
            } else if span.1 >= view.scroll + height {
                view.scroll = span.1 + 1 - height;
            }
            lines = lines.split_off(view.scroll.min(lines.len()));
        }
        frame.render_widget(Paragraph::new(lines), list);
        let line = if !self.error.is_empty() {
            Line::styled(
                crate::sandboxes_ui::refusal(&self.error).to_owned(),
                Style::default().fg(RED),
            )
        } else if !self.notice.is_empty() {
            Line::styled(self.notice.clone(), muted)
        } else {
            Line::default()
        };
        frame.render_widget(Paragraph::new(line), status);
        let keys = &self.config.keys;
        let hints = crate::dialog::hints(&[
            (keys.label(Action::Down), "move"),
            (keys.label(Action::NextProject), "group"),
            (keys.label(Action::Confirm), "open"),
            (keys.label(Action::Peek), "peek/answer"),
            (keys.label(Action::Tag), "select"),
            (
                if self.tags.is_empty() {
                    String::new()
                } else {
                    keys.label(Action::ApproveTagged)
                },
                "approve selected",
            ),
            (keys.label(Action::ByState), "projects"),
            (keys.label(Action::Help), "help"),
        ]);
        frame.render_widget(Paragraph::new(hints), foot);
        self.draw_mode_overlay(frame);
        if matches!(self.mode, Mode::Help) {
            let legend = format!(
                "{} or {} returns.",
                keys_label(self, Action::Help),
                keys_label(self, Action::Cancel)
            );
            let help = self.help_text(frame.area(), &legend);
            self.overlay(frame, "Keys", help, 140);
        }
    }

    fn who(&self, agent: &Agent) -> Who {
        Who {
            provider: agent.provider.as_str().to_owned(),
            pid: agent.pid,
            session_id: agent.session_id.clone(),
            process_key: self
                .sandbox(agent.pid)
                .map(|sandbox| sandbox.process_key.clone()),
            title: if agent.title.is_empty() {
                crate::harnesses::name(agent.provider.as_str())
            } else {
                agent.title.split_whitespace().collect::<Vec<_>>().join(" ")
            },
        }
    }

    /// Opens the question or approval of the agent an entry names.
    fn peek_agent(&mut self, id: &str, socket: &std::path::Path) {
        let Some(agent) = self.live_agent(id).cloned() else {
            return;
        };
        self.peek(&agent, socket);
    }

    /// `K`: the selected row's agent, in the tree.
    pub(super) fn peek_selected(&mut self, socket: &std::path::Path) {
        if self.focus == Focus::History {
            self.error =
                "Peek works on the list's agents; press the history key to go back to them.".into();
            return;
        }
        let agents: Vec<Agent> = self
            .rows
            .get(self.selected)
            .map(|row| {
                row_agents(row, &self.panes, &self.unplaced)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        // A tab holding several agents peeks at the first that asks.
        let asking = agents
            .iter()
            .find(|agent| waiting_state(agent).needs_attention());
        match (asking, agents.as_slice()) {
            (Some(agent), _) | (None, [agent]) => self.peek(agent, socket),
            _ => self.error = "None of its agents asks anything.".into(),
        }
    }

    pub(super) fn peek(&mut self, agent: &Agent, socket: &std::path::Path) {
        let who = self.who(agent);
        let asks = match waiting_state(agent) {
            AgentState::Approval => true,
            AgentState::Question => false,
            _ => {
                self.notice = format!("{} asks nothing.", who.title);
                return;
            }
        };
        match read_peek(socket, who, asks) {
            Ok(peek) => self.mode = Mode::Peek(Box::new(peek)),
            Err(error) => self.error = error,
        }
    }

    /// The keys while a peek is open: a number answers; Esc closes.
    pub(super) fn peek_key(&mut self, key: KeyEvent, socket: &std::path::Path) {
        let Mode::Peek(peek) = &self.mode else {
            return;
        };
        let peek = peek.clone();
        let action = self.config.keys.action(key);
        if matches!(action, Some(Action::Cancel | Action::Peek | Action::Quit))
            || matches!(key.code, KeyCode::Char(' '))
        {
            self.mode = Mode::Normal;
            return;
        }
        let KeyCode::Char(digit @ '1'..='9') = key.code else {
            return;
        };
        if !crate::keys::plain(&key) {
            return;
        }
        let n = digit as usize - '1' as usize;
        let choices = match &peek.answers {
            Answers::Question { options, .. } => options.len().min(9),
            Answers::Approval { .. } => 2,
            Answers::Elsewhere => 0,
        };
        if n >= choices {
            return;
        }
        match send_answer(socket, &peek, n) {
            Ok(done) => self.notice = done,
            Err(error) => self.error = error,
        }
        self.mode = Mode::Normal;
    }

    pub(super) fn draw_peek(&mut self, frame: &mut Frame) {
        let Mode::Peek(peek) = &self.mode else {
            return;
        };
        let peek = peek.clone();
        let keys = &self.config.keys;
        let mut lines: Vec<Line> = peek
            .lines
            .iter()
            .map(|line| Line::raw(line.clone()))
            .collect();
        lines.push(Line::raw(""));
        match &peek.answers {
            Answers::Question { options, .. } => {
                for (i, option) in options.iter().take(9).enumerate() {
                    lines.push(Line::from(vec![
                        Span::styled(format!("{} ", i + 1), Style::default().fg(BLUE)),
                        Span::raw(option.clone()),
                    ]));
                }
            }
            Answers::Approval { .. } => {
                lines.push(Line::from(vec![
                    Span::styled("1 ", Style::default().fg(BLUE)),
                    Span::raw("Allow once"),
                ]));
                lines.push(Line::from(vec![
                    Span::styled("2 ", Style::default().fg(BLUE)),
                    Span::raw("Deny"),
                ]));
            }
            Answers::Elsewhere => lines.push(Line::styled(
                "Open it to answer.",
                Style::default().fg(MUTED),
            )),
        }
        lines.push(Line::raw(""));
        let legend = match &peek.answers {
            Answers::Question { options, .. } => {
                format!(
                    "1-{} answers · {} closes",
                    options.len().min(9),
                    keys.label(Action::Cancel)
                )
            }
            Answers::Approval { .. } => {
                format!("1-2 answer · {} closes", keys.label(Action::Cancel))
            }
            Answers::Elsewhere => format!("{} closes", keys.label(Action::Cancel)),
        };
        lines.push(Line::styled(legend, Style::default().fg(MUTED)));
        let title = format!("{} · {}", peek.who.title, peek.who.provider);
        self.overlay(frame, &title, lines, 90);
    }

    /// `B`: allow the tagged agents' open approvals together, after asking.
    /// Whether a tagged agent waits on an approval.
    pub(super) fn tagged_approvals(&self) -> bool {
        self.rows
            .iter()
            .filter(|row| self.tags.contains(&row.key))
            .any(|row| {
                row_agents(row, &self.panes, &self.unplaced)
                    .any(|agent| agent.state == State::Approval)
            })
    }

    pub(super) fn approve_mode(&mut self, socket: &std::path::Path) {
        let mut seen = HashSet::new();
        let agents: Vec<Agent> = self
            .rows
            .iter()
            .filter(|row| self.tags.contains(&row.key))
            .flat_map(|row| row_agents(row, &self.panes, &self.unplaced).cloned())
            .filter(|agent| {
                agent.state == State::Approval && seen.insert((agent.provider.clone(), agent.pid))
            })
            .collect();
        if agents.is_empty() {
            self.error = "None of the selected agents waits on an approval; select them with the select key.".into();
            return;
        }
        let mut pending = Vec::new();
        for agent in &agents {
            match read_pending(socket, self.who(agent)) {
                Ok(item) => pending.push(item),
                Err(error) => {
                    self.error = error;
                    return;
                }
            }
        }
        self.mode = Mode::Approve(pending);
    }

    pub(super) fn approve_key(&mut self, key: KeyEvent, socket: &std::path::Path) {
        let Mode::Approve(pending) = &self.mode else {
            return;
        };
        let pending = pending.clone();
        match self.config.keys.action(key) {
            Some(Action::Cancel | Action::Quit) => self.mode = Mode::Normal,
            Some(Action::Confirm) => {
                let mut allowed = 0;
                let mut refused = Vec::new();
                for item in &pending {
                    match send_approval(socket, item, true) {
                        Ok(()) => allowed += 1,
                        Err(error) => refused.push(error),
                    }
                }
                self.tags.clear();
                self.mode = Mode::Normal;
                if refused.is_empty() {
                    self.notice = format!("Allowed {allowed} once.");
                } else {
                    self.error = format!("Allowed {allowed}; {}", refused.join(" "));
                }
            }
            _ => {}
        }
    }

    pub(super) fn draw_approve(&mut self, frame: &mut Frame) {
        let Mode::Approve(pending) = &self.mode else {
            return;
        };
        let pending = pending.clone();
        let mut lines = Vec::new();
        for item in &pending {
            lines.push(Line::styled(
                item.who.title.clone(),
                Style::default().fg(FG),
            ));
            lines.push(Line::styled(
                format!("  {} {}", item.tool, item.command),
                Style::default().fg(MUTED),
            ));
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            format!(
                "{} allows each once · {} cancels",
                self.config.keys.label(Action::Confirm),
                self.config.keys.label(Action::Cancel)
            ),
            Style::default().fg(MUTED),
        ));
        let title = if pending.len() == 1 {
            "Allow 1 approval once".to_owned()
        } else {
            format!("Allow {} approvals once", pending.len())
        };
        self.overlay(frame, &title, lines, 90);
    }
}

fn keys_label(app: &App, action: Action) -> String {
    app.config.keys.label(action)
}

/// Reads the open question (`asks` false) or approval of `who`.
fn read_peek(socket: &std::path::Path, who: Who, asks: bool) -> Result<Peek, String> {
    let handle = App::handle_for(socket, &who)?;
    let worker = crate::server::shared(socket).map_err(|error| format!("{error:#}"))?;
    if asks {
        let read = worker
            .request(&ReadAgentApproval { id: handle.clone() })
            .map_err(|error| format!("{error:#}"))?;
        let Some(approval) = read.approval else {
            return Ok(Peek {
                who,
                handle,
                lines: vec!["Its terminal holds the approval.".into()],
                answers: Answers::Elsewhere,
            });
        };
        let mut lines = vec![format!("Approve {}?", approval.tool)];
        let command = command_of(&approval);
        if !command.is_empty() {
            lines.push(command);
        }
        lines.extend(approval.reason.clone());
        return Ok(Peek {
            who,
            handle,
            lines,
            answers: Answers::Approval {
                approval: approval.id,
            },
        });
    }
    let read = worker
        .request(&ReadAgentQuestion { id: handle.clone() })
        .map_err(|error| format!("{error:#}"))?;
    let Some(question) = read.question else {
        return Ok(Peek {
            who,
            handle,
            lines: vec!["Its terminal holds the question.".into()],
            answers: Answers::Elsewhere,
        });
    };
    let lines: Vec<String> = question
        .questions
        .iter()
        .map(|item| item.question.clone())
        .collect();
    let answers = match question.questions.as_slice() {
        [item] if !item.multi && !item.options.is_empty() => Answers::Question {
            question: question.id.clone(),
            item: item.id.clone(),
            options: item
                .options
                .iter()
                .map(|option| option.label.clone())
                .collect(),
        },
        _ => Answers::Elsewhere,
    };
    Ok(Peek {
        who,
        handle,
        lines,
        answers,
    })
}

fn read_pending(socket: &std::path::Path, who: Who) -> Result<Pending, String> {
    let handle = App::handle_for(socket, &who)?;
    let worker = crate::server::shared(socket).map_err(|error| format!("{error:#}"))?;
    let read = worker
        .request(&ReadAgentApproval { id: handle.clone() })
        .map_err(|error| format!("{error:#}"))?;
    let approval = read.approval.ok_or_else(|| {
        format!(
            "{} has no approval open that can be answered here.",
            who.title
        )
    })?;
    Ok(Pending {
        handle,
        approval: approval.id.clone(),
        tool: approval.tool.clone(),
        command: command_of(&approval),
        who,
    })
}

/// Sends the `n`th answer of a peek, once; never again when unconfirmed.
fn send_answer(socket: &std::path::Path, peek: &Peek, n: usize) -> Result<String, String> {
    let unconfirmed = |error: anyhow::Error| {
        format!(
            "The worker did not confirm the answer, so it may have arrived; it was not sent again: {error:#}"
        )
    };
    let worker = crate::server::shared(socket).map_err(|error| format!("{error:#}"))?;
    match &peek.answers {
        Answers::Question {
            question,
            item,
            options,
        } => {
            let reply = worker
                .request(&AnswerAgentQuestion {
                    id: peek.handle.clone(),
                    question_id: question.clone(),
                    answers: vec![Answer {
                        id: item.clone(),
                        selected_options: vec![options[n].clone()],
                        custom_input: None,
                        note: None,
                    }],
                    cancel: false,
                })
                .map_err(unconfirmed)?;
            if reply.submitted {
                Ok(format!("Answered {}: {}.", peek.who.title, options[n]))
            } else {
                Err(format!(
                    "{} no longer asks that; nothing was sent.",
                    peek.who.title
                ))
            }
        }
        Answers::Approval { approval } => {
            let allow = n == 0;
            let item = Pending {
                who: peek.who.clone(),
                handle: peek.handle.clone(),
                approval: approval.clone(),
                tool: String::new(),
                command: String::new(),
            };
            send_approval(socket, &item, allow)?;
            Ok(if allow {
                format!("Allowed once for {}.", peek.who.title)
            } else {
                format!("Denied for {}.", peek.who.title)
            })
        }
        Answers::Elsewhere => Err("Open it to answer.".into()),
    }
}

fn send_approval(socket: &std::path::Path, item: &Pending, allow: bool) -> Result<(), String> {
    let worker = crate::server::shared(socket).map_err(|error| format!("{error:#}"))?;
    let reply = worker
        .request(&AnswerAgentApproval {
            id: item.handle.clone(),
            approval_id: item.approval.clone(),
            allow,
        })
        .map_err(|error| {
            format!(
                "The worker did not confirm {}'s answer, so it may have arrived; it was not sent again: {error:#}",
                item.who.title
            )
        })?;
    if reply.answered {
        Ok(())
    } else {
        Err(format!(
            "{} no longer waits on that approval.",
            item.who.title
        ))
    }
}

impl App {
    fn handle_for(socket: &std::path::Path, who: &Who) -> Result<String, String> {
        let worker = crate::server::shared(socket).map_err(|error| format!("{error:#}"))?;
        worker
            .request(&ListAgents {})
            .map_err(|error| format!("{error:#}"))?
            .agents
            .into_iter()
            .find(|agent| match &who.process_key {
                Some(key) => &agent.process_key == key,
                None => {
                    agent.pid == who.pid
                        && agent.provider.as_str() == who.provider
                        && agent.sandbox.is_none()
                        && agent.worker.is_none()
                        && agent.shared.is_none()
                        && (agent.session_id.is_empty()
                            || who.session_id.is_empty()
                            || agent.session_id == who.session_id)
                }
            })
            .map(|agent| agent.id)
            .ok_or_else(|| format!("{} is gone.", who.title))
    }
}
