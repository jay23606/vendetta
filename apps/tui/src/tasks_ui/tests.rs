//! Tests for personal tasks and week calendar views, dates, edits, and keys.

use super::*;
use crossterm::event::KeyModifiers;

fn athens() -> Tz {
    "Europe/Athens".parse().unwrap()
}

fn snapshot() -> Value {
    json!({
        "complete": true,
        "timezone": "Europe/Athens",
        "pending": [{}],
        "project_names": {"vendetta": "Vendetta"},
        "tasks": [
            {"id": "late", "hash": "h1", "title": "Pay invoice", "status": "open", "priority": "normal",
             "deadline": {"date": "2026-10-20", "zone": "Europe/Athens"}, "project_ids": []},
            {"id": "call", "hash": "h2", "title": "Call", "status": "in_progress", "priority": "urgent",
             "scheduled": {"instant": "2026-10-26T12:30:00Z", "zone": "Europe/Athens"}, "project_ids": ["vendetta"]},
            {"id": "plan", "hash": "h3", "title": "Plan", "status": "open", "priority": "high",
             "scheduled": {"date": "2026-10-22", "zone": "Europe/Athens"}, "project_ids": ["vendetta"]},
            {"id": "idea", "hash": "h4", "title": "Someday", "status": "open", "priority": "low", "project_ids": []},
            {"id": "gone", "hash": "h5", "title": "Old", "status": "done", "priority": "low", "project_ids": []},
            {"id": "broken", "title": "No hash"}
        ]
    })
}

#[test]
fn incomplete_snapshots_are_never_shown_as_shorter_lists() {
    assert!(TaskList::parse(&json!({"complete": false, "tasks": []})).is_err());
    let list = TaskList::parse(&snapshot()).unwrap();
    assert_eq!(list.tasks.len(), 5);
    assert_eq!(list.pending, 1);
    assert_eq!(list.open_in("vendetta"), 2);
    assert_eq!(list.name("vendetta"), "Vendetta");
}

#[test]
fn list_groups_personal_first_and_orders_overdue_then_due_then_priority() {
    let list = TaskList::parse(&snapshot()).unwrap();
    let now = parse_at("2026-10-26T08:00:00Z");
    let groups: Vec<(Option<&str>, Vec<&str>)> = list
        .grouped(now)
        .into_iter()
        .map(|(p, tasks)| (p, tasks.iter().map(|t| t.id.as_str()).collect()))
        .collect();
    assert_eq!(
        groups,
        vec![
            (None, vec!["late", "idea"]),
            (Some("vendetta"), vec!["plan", "call"])
        ]
    );
}

#[test]
fn overview_tasks_are_those_due_or_starting_by_the_end_of_today() {
    let mut snapshot = snapshot();
    snapshot["tasks"].as_array_mut().unwrap().extend([
        json!({"id": "tomorrow", "hash": "h6", "title": "Later", "status": "open", "priority": "normal",
            "deadline": {"date": "2026-10-27", "zone": "Europe/Athens"}, "project_ids": []}),
        json!({"id": "asleep", "hash": "h7", "title": "Snoozed", "status": "open", "priority": "normal",
            "deadline": {"date": "2026-10-21", "zone": "Europe/Athens"},
            "snoozed_until": "2026-10-27T06:00:00Z", "project_ids": []}),
    ]);
    let list = TaskList::parse(&snapshot).unwrap();
    let today = list.today(parse_at("2026-10-26T08:00:00Z"));
    let ids: Vec<_> = today.items.iter().map(|task| task.id.as_str()).collect();
    assert_eq!(ids, ["late", "plan", "call"]);
    assert!(today.items[0].overdue);
    assert!(today.items[0].all_day);
    assert_eq!(today.items[2].project.as_deref(), Some("Vendetta"));
    assert!(!today.items[2].all_day);
    assert_eq!(today.pending, 1);
}

#[test]
fn agenda_moves_passed_starts_and_overdue_deadlines_to_today() {
    let list = TaskList::parse(&snapshot()).unwrap();
    let now = parse_at("2026-10-26T08:00:00Z");
    let today = NaiveDate::from_ymd_opt(2026, 10, 26).unwrap();
    let entries: Vec<(&str, EntryKind, bool, bool)> = list
        .agenda(today, now)
        .iter()
        .map(|e| (e.task.id.as_str(), e.kind, e.time.is_some(), e.late))
        .collect();
    assert_eq!(
        entries,
        vec![
            ("late", EntryKind::Deadline, false, true),
            ("plan", EntryKind::Start, false, false),
            ("call", EntryKind::Start, true, false),
        ]
    );
    // A passed start leaves its own day.
    assert!(
        list.agenda(NaiveDate::from_ymd_opt(2026, 10, 22).unwrap(), now)
            .is_empty()
    );
}

#[test]
fn typed_dates_read_in_the_hub_zone() {
    let zone = athens();
    let today = NaiveDate::from_ymd_opt(2026, 10, 26).unwrap(); // Monday
    let day = |y, m, d| {
        Some(HubTime::Day(
            NaiveDate::from_ymd_opt(y, m, d).unwrap(),
            zone,
        ))
    };
    assert_eq!(parse_when("", zone, today).unwrap(), None);
    assert_eq!(
        parse_when("tomorrow", zone, today).unwrap(),
        day(2026, 10, 27)
    );
    assert_eq!(parse_when("mon", zone, today).unwrap(), day(2026, 11, 2));
    assert_eq!(parse_when("Fri", zone, today).unwrap(), day(2026, 10, 30));
    assert_eq!(parse_when("+2w", zone, today).unwrap(), day(2026, 11, 9));
    assert_eq!(parse_when("11-02", zone, today).unwrap(), day(2026, 11, 2));
    assert_eq!(
        parse_when("2026-11-02 14:30", zone, today).unwrap(),
        Some(HubTime::Moment(parse_at("2026-11-02T12:30:00Z"), zone))
    );
    assert_eq!(
        parse_when("09:15", zone, today).unwrap(),
        Some(HubTime::Moment(parse_at("2026-10-26T07:15:00Z"), zone))
    );
    assert!(parse_when("someday", zone, today).is_err());
    assert!(parse_when("fri sat", zone, today).is_err());
    let moment = HubTime::Moment(parse_at("2026-11-02T12:30:00Z"), zone);
    assert_eq!(moment.text(), "2026-11-02 14:30");
    assert_eq!(
        moment.json(),
        json!({"instant": "2026-11-02T12:30:00Z", "zone": "Europe/Athens"})
    );
}

#[test]
fn edits_state_dates_explicitly_and_send_only_changed_fields() {
    let list = TaskList::parse(&snapshot()).unwrap();
    let task = list.tasks.iter().find(|t| t.id == "call").unwrap();
    let mut editor = Editor::new(Some(task));
    let patch = editor.patch(list.zone).unwrap();
    assert_eq!(
        Value::Object(patch),
        json!({"title": "Call", "scheduled": task.scheduled.as_ref().unwrap().json(), "deadline": null})
    );
    editor.priority = Priority::Low;
    editor.projects = "vendetta, dot".into();
    editor.due = "2026-11-03".into();
    let patch = editor.patch(list.zone).unwrap();
    assert_eq!(patch["priority"], "low");
    assert_eq!(patch["project_ids"], json!(["vendetta", "dot"]));
    assert_eq!(
        patch["deadline"],
        json!({"date": "2026-11-03", "zone": "Europe/Athens"})
    );
    editor.title = "  ".into();
    assert!(editor.patch(list.zone).is_err());
    let fresh = Editor::new(None);
    assert!(fresh.patch(list.zone).is_err());
}

#[test]
fn snoozes_land_on_hub_local_times() {
    let zone = athens();
    let now = parse_at("2026-10-30T16:00:00Z"); // Friday 18:00 in Athens
    assert_eq!(
        Snooze::Evening.until(zone, now),
        parse_at("2026-10-31T16:00:00Z")
    );
    assert_eq!(
        Snooze::Tomorrow.until(zone, now),
        parse_at("2026-10-31T07:00:00Z")
    );
    // Monday after the DST change is EET again.
    assert_eq!(
        Snooze::Week.until(zone, now),
        parse_at("2026-11-02T07:00:00Z")
    );
}

#[test]
fn letters_open_menus_and_editors_without_contacting_the_hub() {
    let hub = Hub::Ready(TaskList::parse(&snapshot()).unwrap());
    let mut screen = Screen::new(std::path::Path::new("/unused"), None);
    let keys = Keys::default();
    let press = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::empty());
    screen.key(press('j'), &keys, &hub);
    assert_eq!(screen.selected.as_deref(), Some("idea"));
    screen.key(press('s'), &keys, &hub);
    assert!(matches!(&screen.page, Page::Menu(menu) if menu.title.starts_with("Snooze")));
    screen.key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()),
        &keys,
        &hub,
    );
    screen.key(press('e'), &keys, &hub);
    assert!(matches!(&screen.page, Page::Edit(editor) if editor.title == "Someday"));
    // Letters are text in the editor, never commands.
    screen.key(press('q'), &keys, &hub);
    assert!(matches!(&screen.page, Page::Edit(editor) if editor.title == "Somedayq"));
    screen.key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()),
        &keys,
        &hub,
    );
    screen.key(
        KeyEvent::new(KeyCode::Tab, KeyModifiers::empty()),
        &keys,
        &hub,
    );
    assert!(screen.view == View::Week);
    assert!(!screen.busy());
    assert!(screen.key(press('q'), &keys, &hub));
}

#[test]
fn a_pending_change_blocks_keys_and_an_error_is_never_retried() {
    let hub = Hub::Ready(TaskList::parse(&snapshot()).unwrap());
    let mut screen = Screen::new(std::path::Path::new("/unused"), None);
    let keys = Keys::default();
    let (sender, receiver) = mpsc::channel();
    screen.set_pending_for_test(receiver);
    assert!(!screen.key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::empty()),
        &keys,
        &hub
    ));
    sender.send(Err("timed out".into())).unwrap();
    screen.poll();
    assert!(!screen.busy() && screen.failed);
    assert!(screen.message.contains("may or may not have applied"));
}

#[test]
fn question_mark_lists_the_keys_and_end_reaches_the_days_last_entry() {
    let hub = Hub::Ready(TaskList::parse(&snapshot()).unwrap());
    let Hub::Ready(list) = &hub else {
        unreachable!()
    };
    let mut screen = Screen::new(std::path::Path::new("/unused"), None);
    let keys = Keys::default();
    let key = |code| KeyEvent::new(code, KeyModifiers::empty());
    let drawn = |screen: &Screen| {
        crate::test_support::screen(120, 40, |frame| screen.draw(frame, &keys, &hub))
    };
    assert!(!screen.key(key(KeyCode::Char('?')), &keys, &hub));
    let shown = drawn(&screen);
    assert!(
        shown.contains("Task keys") && shown.contains("Snooze"),
        "{shown}"
    );
    // Letters do nothing under it; Esc closes it, not the screen.
    screen.key(key(KeyCode::Char('n')), &keys, &hub);
    assert!(matches!(screen.page, Page::Main));
    assert!(!screen.key(key(KeyCode::Esc), &keys, &hub));
    assert!(!screen.help && !drawn(&screen).contains("Task keys"));
    // The week: End and G reach the day's last entry.
    screen.key(key(KeyCode::Tab), &keys, &hub);
    // Today holds what started before and what is overdue.
    let count = list.agenda(screen.day(list), Utc::now()).len();
    assert!(count > 1, "{count}");
    screen.key(key(KeyCode::End), &keys, &hub);
    assert_eq!(screen.entry, count - 1);
    screen.entry = 0;
    screen.key(key(KeyCode::Char('G')), &keys, &hub);
    assert_eq!(screen.entry, count - 1);
    assert!(drawn(&screen).contains("?\u{a0}keys"));
}

fn parse_at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}
