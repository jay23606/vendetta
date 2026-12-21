//! Tasks and calendar key, paste, and action menu handling.

use super::*;

impl Screen {
    pub(super) fn actions(&self, task: Option<(&Task, bool)>) -> Vec<dialog::Item<Act>> {
        use dialog::Item;
        let mut items = Vec::new();
        match task {
            Some((_, true)) => items.push(Item::new('o', "Reopen", Act::Reopen)),
            Some(_) => {
                items.push(Item::new('d', "Done", Act::Done));
                items.push(Item::new('e', "Edit", Act::Edit));
                items.push(Item::new('s', "Snooze…", Act::SnoozeMenu));
                items.push(Item::new('p', "Priority…", Act::PriorityMenu));
                items.push(Item::new('u', "Status…", Act::StatusMenu));
                items.push(Item::new('c', "Cancel task", Act::Cancel).danger());
            }
            None => {}
        }
        items.push(Item::new('n', "New task", Act::New));
        if self.view == View::Week {
            items.push(Item::new('t', "Today", Act::Today));
        }
        items.push(Item::new('r', "Refresh", Act::Refresh));
        items
    }

    pub(super) fn perform(&mut self, act: Act, list: &TaskList) {
        use dialog::Item;
        self.page = Page::Main;
        let selected = self.current(list).map(|(task, _)| task.clone());
        let task = selected.as_ref();
        let field = |key: &str, value: Value| {
            let mut patch = Map::new();
            patch.insert(key.into(), value);
            patch
        };
        let needs_task = !matches!(act, Act::New | Act::Today | Act::Refresh);
        if needs_task && task.is_none() {
            return;
        }
        let title = task.map_or(String::new(), |t| t.title.clone());
        match act {
            Act::New => self.page = Page::Edit(Box::new(Editor::new(None))),
            Act::Edit => self.page = Page::Edit(Box::new(Editor::new(task))),
            Act::Done => self.send(act, task, field("status", json!("done"))),
            Act::Reopen => self.send(act, task, field("status", json!("open"))),
            Act::Cancel => self.send(act, task, field("status", json!("canceled"))),
            Act::Status(status) => self.send(act, task, field("status", json!(status.as_str()))),
            Act::Priority(priority) => {
                self.send(act, task, field("priority", json!(priority.as_str())))
            }
            // Snoozing changes only the snooze; deadlines and starts stay where they are.
            Act::Snooze(choice) => {
                let until = choice.until(list.zone, Utc::now());
                self.send(
                    act,
                    task,
                    field(
                        "snoozed_until",
                        json!(until.to_rfc3339_opts(SecondsFormat::Secs, true)),
                    ),
                )
            }
            Act::Unsnooze => self.send(act, task, field("snoozed_until", Value::Null)),
            Act::SnoozeMenu => {
                let mut items = vec![
                    Item::new('1', "In an hour", Act::Snooze(Snooze::Hour)),
                    Item::new('2', "This evening", Act::Snooze(Snooze::Evening)),
                    Item::new('3', "Tomorrow morning", Act::Snooze(Snooze::Tomorrow)),
                    Item::new('4', "Next week", Act::Snooze(Snooze::Week)),
                ];
                if task.is_some_and(|t| t.snoozed(Utc::now())) {
                    items.push(Item::new('0', "Stop snoozing", Act::Unsnooze));
                }
                self.page = Page::Menu(dialog::Menu::new(format!("Snooze {title}"), items));
            }
            Act::PriorityMenu => {
                let current = task.map(|t| t.priority);
                let items = Priority::ALL
                    .iter()
                    .rev()
                    .zip(['4', '3', '2', '1'])
                    .map(|(p, key)| {
                        Item::new(key, p.label(), Act::Priority(*p)).checked(current == Some(*p))
                    })
                    .collect();
                self.page = Page::Menu(dialog::Menu::new("Priority", items));
            }
            Act::StatusMenu => {
                let current = task.map(|t| t.status);
                let items = Status::ACTIVE
                    .iter()
                    .zip(['o', 'i', 'b'])
                    .map(|(s, key)| {
                        Item::new(key, s.label(), Act::Status(*s)).checked(current == Some(*s))
                    })
                    .collect();
                self.page = Page::Menu(dialog::Menu::new("Status", items));
            }
            Act::Today => {
                self.day = None;
                self.entry = 0;
            }
            Act::Refresh => {
                if let Some(refresh) = &self.refresh {
                    let _ = refresh.try_send(());
                }
                self.message = "Refreshing…".into();
                self.failed = false;
            }
        }
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if self.pending.is_some() {
            return;
        }
        if let Page::Edit(editor) = &mut self.page {
            let multiline = editor.selected == 1;
            if text
                .chars()
                .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\t')))
            {
                self.message = "Paste contains unsupported control characters".into();
                self.failed = true;
                return;
            }
            let field = editor.selected;
            if let Some(value) = editor.text(field) {
                value.push_str(text);
            }
        }
    }

    /// Returns true when the screen closes.
    pub(crate) fn key(&mut self, key: KeyEvent, keys: &Keys, hub: &Hub) -> bool {
        let action = keys.action(key);
        if self.help {
            if matches!(action, Some(Action::Help | Action::Cancel | Action::Quit)) {
                self.help = false;
            }
            return false;
        }
        if self.pending.is_some() {
            return false;
        }
        let plain = crate::keys::plain(&key);
        let Some(list) = hub.list() else {
            return matches!(action, Some(Action::Cancel | Action::Quit));
        };
        if let Page::Menu(menu) = &mut self.page {
            match menu.key(key, keys) {
                dialog::Pick::Chosen(act) => self.perform(act, list),
                dialog::Pick::Closed => self.page = Page::Main,
                dialog::Pick::None => {}
            }
            return false;
        }
        if let Page::Edit(editor) = &mut self.page {
            let field = editor.selected;
            let choice = matches!(field, 4 | 5);
            if let KeyCode::Char(c) = key.code
                && plain
                && !choice
            {
                if let Some(value) = editor.text(field) {
                    value.push(c);
                }
                return false;
            }
            match action {
                Some(Action::Cancel) => {
                    self.page = Page::Main;
                    self.message.clear();
                    self.failed = false;
                }
                Some(Action::NextProject | Action::Down) => {
                    editor.selected = crate::select::next(field, LABELS.len())
                }
                Some(Action::PreviousProject | Action::Up) => {
                    editor.selected = (field + LABELS.len() - 1) % LABELS.len()
                }
                Some(Action::Collapse | Action::Expand | Action::ToggleBranch) if choice => {
                    let back = action == Some(Action::Collapse);
                    if field == 4 {
                        let i = Priority::ALL
                            .iter()
                            .position(|p| *p == editor.priority)
                            .unwrap_or(1);
                        editor.priority =
                            Priority::ALL[if back { (i + 3) % 4 } else { (i + 1) % 4 }];
                    } else {
                        let i = Status::ACTIVE
                            .iter()
                            .position(|s| *s == editor.status)
                            .unwrap_or(0);
                        editor.status =
                            Status::ACTIVE[if back { (i + 2) % 3 } else { (i + 1) % 3 }];
                    }
                }
                Some(Action::Backspace) => {
                    if let Some(value) = editor.text(field) {
                        value.pop();
                    }
                }
                Some(Action::ClearInput) => {
                    if let Some(value) = editor.text(field) {
                        value.clear();
                    }
                }
                Some(Action::Confirm) => match editor.patch(list.zone) {
                    Ok(patch) => {
                        let task = editor.task.clone();
                        let act = if task.is_some() { Act::Edit } else { Act::New };
                        self.send(act, task.as_ref(), patch);
                    }
                    Err(error) => {
                        self.message = error;
                        self.failed = true;
                    }
                },
                _ => {}
            }
            return false;
        }
        let now = Utc::now();
        match (self.view, action) {
            (_, Some(Action::Cancel | Action::Quit)) => return true,
            (_, Some(Action::Help)) => {
                self.help = true;
                return false;
            }
            (_, Some(Action::NextProject | Action::PreviousProject)) => {
                self.view = if self.view == View::List {
                    View::Week
                } else {
                    View::List
                };
                return false;
            }
            (
                View::List,
                Some(
                    Action::Down
                    | Action::Up
                    | Action::PageDown
                    | Action::PageUp
                    | Action::First
                    | Action::Last,
                ),
            ) => {
                let tasks = self.list_tasks(list, now);
                let last = tasks.len().saturating_sub(1);
                let index = self
                    .selected
                    .as_ref()
                    .and_then(|id| tasks.iter().position(|(t, _)| &t.id == id))
                    .unwrap_or(0);
                let index = match action {
                    Some(Action::Down) => (index + 1).min(last),
                    Some(Action::Up) => index.saturating_sub(1),
                    Some(Action::PageDown) => (index + 10).min(last),
                    Some(Action::PageUp) => index.saturating_sub(10),
                    Some(Action::First) => 0,
                    _ => last,
                };
                self.selected = tasks.get(index).map(|(t, _)| t.id.clone());
                return false;
            }
            (
                View::Week,
                Some(Action::Collapse | Action::Expand | Action::PageDown | Action::PageUp),
            ) => {
                let days = match action {
                    Some(Action::Collapse) => -1,
                    Some(Action::Expand) => 1,
                    Some(Action::PageUp) => -7,
                    _ => 7,
                };
                self.day = self.day(list).checked_add_signed(Duration::days(days));
                self.entry = 0;
                return false;
            }
            (View::Week, Some(Action::Down | Action::Up)) => {
                let count = list.agenda(self.day(list), now).len();
                self.entry = if action == Some(Action::Down) {
                    crate::select::down(self.entry, count)
                } else {
                    self.entry.saturating_sub(1)
                };
                return false;
            }
            (View::Week, Some(Action::First)) => {
                self.perform(Act::Today, list);
                return false;
            }
            // The day's last entry, as Home is today's first.
            (View::Week, Some(Action::Last)) => {
                self.entry = list.agenda(self.day(list), now).len().saturating_sub(1);
                return false;
            }
            _ => {}
        }
        let current = self.current(list).map(|(task, done)| (task.clone(), done));
        if let Some((task, _)) = &current {
            self.selected = Some(task.id.clone());
        }
        let actions = self.actions(current.as_ref().map(|(task, done)| (task, *done)));
        if action == Some(Action::Confirm) {
            let title = current.as_ref().map_or("Tasks".to_owned(), |(task, _)| {
                dialog::head(&task.title, 40)
            });
            self.page = Page::Menu(dialog::Menu::new(title, actions));
        } else if let KeyCode::Char(c) = key.code
            && plain
            && let Some(item) = actions.iter().find(|item| item.key == c)
        {
            let act = item.value;
            self.perform(act, list);
        }
        false
    }
}
