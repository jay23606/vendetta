//! Personal tasks and their calendar from the plugin serving the `tasks`
//! service (docs/protocol.md, "Tasks"). Every edit goes through its guarded
//! `task_mutate`, so the app and Telegram show the same thing. Calls never
//! run on the input thread.
use crate::{
    dialog::{self, BLUE, FG, GREEN, MUTED, PEACH, RED, SURFACE, YELLOW},
    keys::{Action, Keys},
};
use chrono::{DateTime, Datelike, Duration, NaiveDate, SecondsFormat, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Paragraph, Wrap},
};
use serde_json::{Map, Value, json};
use std::sync::mpsc;
pub(crate) use vendetta_ui_common::tasks::*;

mod draw;
mod input;

#[cfg(test)]
mod tests;

fn status_mark(status: Status) -> (&'static str, Color) {
    match status {
        Status::Open => ("○", MUTED),
        Status::InProgress => ("◐", BLUE),
        Status::Blocked => ("⊘", RED),
        Status::Done => ("✓", GREEN),
        Status::Canceled => ("✕", MUTED),
    }
}

fn priority_mark(priority: Priority) -> (&'static str, Color) {
    match priority {
        Priority::Urgent => ("‼ ", RED),
        Priority::High => ("! ", PEACH),
        _ => ("  ", MUTED),
    }
}

/// Whether a `services` listing has a plugin serving tasks.
pub(crate) fn served(listing: &Value) -> bool {
    listing["services"].as_array().is_some_and(|services| {
        services
            .iter()
            .any(|service| service["name"] == vendetta_protocol::tasks::SERVICE)
    })
}

/// The tasks feed as the chooser last read it.
#[derive(Default)]
pub(crate) enum Hub {
    /// No plugin serves tasks, or not this chooser's tmux socket.
    #[default]
    Off,
    Ready(TaskList),
    Failed(String),
}

impl Hub {
    pub(crate) fn list(&self) -> Option<&TaskList> {
        match self {
            Self::Ready(list) => Some(list),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Snooze {
    Hour,
    Evening,
    Tomorrow,
    Week,
}

impl Snooze {
    fn until(self, zone: Tz, now: DateTime<Utc>) -> DateTime<Utc> {
        let today = now.with_timezone(&zone).date_naive();
        let at = |day: NaiveDate, hour| {
            zone.from_local_datetime(&day.and_hms_opt(hour, 0, 0).unwrap_or_default())
                .earliest()
                .map_or(now + Duration::hours(1), |at| at.with_timezone(&Utc))
        };
        let tomorrow = today.succ_opt().unwrap_or(today);
        match self {
            Self::Hour => now + Duration::hours(1),
            Self::Evening => {
                let evening = at(today, 18);
                if evening > now + Duration::minutes(15) {
                    evening
                } else {
                    at(tomorrow, 18)
                }
            }
            Self::Tomorrow => at(tomorrow, 9),
            Self::Week => {
                let mut day = tomorrow;
                while day.weekday() != Weekday::Mon {
                    day = day.succ_opt().unwrap_or(day);
                }
                at(day, 9)
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    New,
    Edit,
    Done,
    Reopen,
    SnoozeMenu,
    PriorityMenu,
    StatusMenu,
    Snooze(Snooze),
    Unsnooze,
    Priority(Priority),
    Status(Status),
    Cancel,
    Today,
    Refresh,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    List,
    Week,
}

const LABELS: [&str; 7] = [
    "Title", "Notes", "Starts", "Due", "Priority", "Status", "Projects",
];

/// The new-task or edit form. Dates are explicit, so words in the title are never read as dates.
struct Editor {
    task: Option<Task>,
    title: String,
    notes: String,
    starts: String,
    due: String,
    projects: String,
    priority: Priority,
    status: Status,
    selected: usize,
}

impl Editor {
    fn new(task: Option<&Task>) -> Self {
        Self {
            title: task.map(|t| t.title.clone()).unwrap_or_default(),
            notes: task.map(|t| t.details.clone()).unwrap_or_default(),
            starts: task
                .and_then(|t| t.scheduled.as_ref())
                .map(HubTime::text)
                .unwrap_or_default(),
            due: task
                .and_then(|t| t.deadline.as_ref())
                .map(HubTime::text)
                .unwrap_or_default(),
            projects: task.map(|t| t.projects.join(", ")).unwrap_or_default(),
            priority: task.map_or(Priority::Normal, |t| t.priority),
            status: task.map_or(Status::Open, |t| t.status),
            task: task.cloned(),
            selected: 0,
        }
    }

    fn text(&mut self, field: usize) -> Option<&mut String> {
        match field {
            0 => Some(&mut self.title),
            1 => Some(&mut self.notes),
            2 => Some(&mut self.starts),
            3 => Some(&mut self.due),
            6 => Some(&mut self.projects),
            _ => None,
        }
    }

    /// A date field's value, keeping an unchanged original exactly.
    fn when(&self, field: usize, zone: Tz) -> Result<Option<HubTime>, String> {
        let (text, original) = match field {
            2 => (
                &self.starts,
                self.task.as_ref().and_then(|t| t.scheduled.as_ref()),
            ),
            _ => (
                &self.due,
                self.task.as_ref().and_then(|t| t.deadline.as_ref()),
            ),
        };
        if let Some(original) = original
            && original.text() == text.trim()
        {
            return Ok(Some(original.clone()));
        }
        parse_when(text, zone, today(zone))
    }

    /// The hub patch for this form: title and both dates always, other fields when changed.
    fn patch(&self, zone: Tz) -> Result<Map<String, Value>, String> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err("Enter a title".into());
        }
        let starts = self.when(2, zone).map_err(|e| format!("Starts: {e}"))?;
        let due = self.when(3, zone).map_err(|e| format!("Due: {e}"))?;
        let mut patch = Map::new();
        patch.insert("title".into(), json!(title));
        patch.insert("scheduled".into(), starts.map_or(Value::Null, |t| t.json()));
        patch.insert("deadline".into(), due.map_or(Value::Null, |t| t.json()));
        let task = self.task.as_ref();
        if self.priority != task.map_or(Priority::Normal, |t| t.priority) {
            patch.insert("priority".into(), json!(self.priority.as_str()));
        }
        if self.status != task.map_or(Status::Open, |t| t.status) {
            patch.insert("status".into(), json!(self.status.as_str()));
        }
        let notes = self.notes.trim();
        if notes.len() > 16 * 1024 {
            return Err("Notes are limited to 16 KiB".into());
        }
        if notes != task.map_or("", |t| t.details.as_str()) {
            patch.insert("details".into(), json!(notes));
        }
        let projects: Vec<&str> = self
            .projects
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if projects
            != task.map_or_else(Vec::new, |t| {
                t.projects.iter().map(String::as_str).collect()
            })
        {
            patch.insert("project_ids".into(), json!(projects));
        }
        Ok(patch)
    }
}

enum Page {
    Main,
    Menu(dialog::Menu<Act>),
    Edit(Box<Editor>),
}

/// The tasks screen: a grouped list or a week calendar, with task actions.
pub(crate) struct Screen {
    /// The chooser's tmux server, whose worker holds the hub.
    socket: std::path::PathBuf,
    refresh: Option<mpsc::SyncSender<()>>,
    view: View,
    /// The selected task's ID.
    selected: Option<String>,
    /// The calendar's day; today until moved.
    day: Option<NaiveDate>,
    entry: usize,
    page: Page,
    message: String,
    failed: bool,
    pending: Option<mpsc::Receiver<Result<Value, String>>>,
    sent: Option<(Act, Option<Task>)>,
    /// Completed here and kept visible so they can be reopened.
    finished: Vec<Task>,
    /// `?`: the keys, over the screen.
    help: bool,
}

fn mutation_id() -> String {
    let id = vendetta_protocol_rt::process::uuid().unwrap_or_else(|_| {
        format!(
            "{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        )
    });
    format!("tui-{id}")
}

impl Screen {
    pub(crate) fn new(socket: &std::path::Path, refresh: Option<mpsc::SyncSender<()>>) -> Self {
        Self {
            socket: socket.to_owned(),
            refresh,
            view: View::List,
            selected: None,
            day: None,
            entry: 0,
            page: Page::Main,
            help: false,
            message: String::new(),
            failed: false,
            pending: None,
            sent: None,
            finished: Vec::new(),
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Opens on the week calendar instead of the list.
    pub(crate) fn calendar(mut self) -> Self {
        self.view = View::Week;
        self
    }

    /// Selects one task, as when opened from the overview.
    pub(crate) fn select_task(&mut self, id: &str) {
        self.selected = Some(id.to_owned());
    }

    /// Selects the first task of a project, as when opened from its header.
    pub(crate) fn select_project(&mut self, hub: &Hub, project: &str) {
        if let Some(list) = hub.list()
            && let Some(task) = list
                .ordered(Utc::now())
                .into_iter()
                .find(|task| task.projects.first().is_some_and(|p| p == project))
        {
            self.selected = Some(task.id.clone());
        }
    }

    #[cfg(test)]
    pub(crate) fn set_pending_for_test(&mut self, receiver: mpsc::Receiver<Result<Value, String>>) {
        self.pending = Some(receiver);
    }

    fn send(&mut self, act: Act, task: Option<&Task>, patch: Map<String, Value>) {
        let mut request = json!({"mutation_id": mutation_id(), "patch": patch});
        if let Some(task) = task {
            request["id"] = json!(task.id);
            request["expected_hash"] = json!(task.hash);
        }
        // The tasks plugin checks the change with the same validator as the app's.
        let socket = self.socket.clone();
        let receiver = crate::background(move || {
            crate::server::shared(&socket)
                .and_then(|server| {
                    server.call(
                        "service_call",
                        json!({"service": vendetta_protocol::tasks::SERVICE,
                            "method": vendetta_protocol::tasks::TASK_MUTATE, "args": request}),
                    )
                })
                .map_err(|error| format!("{error:#}"))
        });
        self.pending = Some(receiver);
        self.sent = Some((act, task.cloned()));
        self.message = "Saving…".into();
        self.failed = false;
    }

    pub(crate) fn poll(&mut self) {
        let Some(receiver) = &self.pending else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The hub request stopped".into()),
        };
        self.pending = None;
        let (act, task) = self.sent.take().unwrap_or((Act::Refresh, None));
        match result {
            Ok(value) => {
                let title = task.as_ref().map_or("", |t| t.title.as_str());
                self.message = match act {
                    Act::New => "Task added".into(),
                    Act::Edit => "Saved".into(),
                    Act::Done => format!("Done: {title}. o reopens it"),
                    Act::Reopen => format!("Reopened {title}"),
                    Act::Snooze(_) => format!("Snoozed {title}"),
                    Act::Unsnooze => format!("{title} is no longer snoozed"),
                    Act::Priority(p) => format!("Priority {}", p.label().to_lowercase()),
                    Act::Status(s) => s.label().into(),
                    Act::Cancel => format!("Canceled {title}"),
                    _ => "Done".into(),
                };
                if act == Act::Done
                    && let Some(mut task) = task
                {
                    if let Some(hash) = value["hash"].as_str() {
                        hash.clone_into(&mut task.hash);
                    }
                    task.status = Status::Done;
                    self.finished.retain(|t| t.id != task.id);
                    self.finished.push(task);
                } else if act == Act::Reopen
                    && let Some(task) = task
                {
                    self.finished.retain(|t| t.id != task.id);
                }
                if matches!(self.page, Page::Edit(_)) {
                    self.page = Page::Main;
                }
            }
            Err(error) => {
                self.message = format!(
                    "{error}. It may or may not have applied; check the list before trying again."
                );
                self.failed = true;
            }
        }
        if let Some(refresh) = &self.refresh {
            let _ = refresh.try_send(());
        }
    }

    /// The task the current view has selected.
    fn current<'a>(&'a self, list: &'a TaskList) -> Option<(&'a Task, bool)> {
        let now = Utc::now();
        match self.view {
            View::List => {
                let ordered = self.list_tasks(list, now);
                self.selected
                    .as_ref()
                    .and_then(|id| ordered.iter().find(|(task, _)| &task.id == id))
                    .or_else(|| ordered.first())
                    .copied()
            }
            View::Week => {
                let entries = list.agenda(self.day(list), now);
                entries
                    .get(self.entry.min(entries.len().saturating_sub(1)))
                    .map(|entry| (entry.task, false))
            }
        }
    }

    /// Tasks in list order with whether each was finished here.
    fn list_tasks<'a>(&'a self, list: &'a TaskList, now: DateTime<Utc>) -> Vec<(&'a Task, bool)> {
        list.grouped(now)
            .into_iter()
            .flat_map(|(_, tasks)| tasks.into_iter().map(|task| (task, false)))
            .chain(self.finished.iter().map(|task| (task, true)))
            .collect()
    }

    fn day(&self, list: &TaskList) -> NaiveDate {
        self.day.unwrap_or_else(|| today(list.zone))
    }
}

impl crate::ui::Screen for Screen {
    fn poll(&mut self) {
        Screen::poll(self);
    }

    fn busy(&self) -> bool {
        Screen::busy(self)
    }

    /// Abort leaves the chooser unless a change is still out.
    fn key(
        &mut self,
        key: KeyEvent,
        context: &crate::ui::ScreenContext,
        _hosts: &crate::terminal::Terminals,
    ) -> crate::ui::Keyed {
        if context.keys.action(key) == Some(Action::Abort) && !Screen::busy(self) {
            crate::ui::Keyed::Quit
        } else if Screen::key(self, key, context.keys, context.hub) {
            crate::ui::Keyed::Close
        } else {
            crate::ui::Keyed::Stay
        }
    }

    fn paste(&mut self, text: &str) {
        Screen::paste(self, text);
    }

    fn draw(&self, frame: &mut Frame, context: &crate::ui::ScreenContext) {
        Screen::draw(self, frame, context.keys, context.hub);
    }
}
