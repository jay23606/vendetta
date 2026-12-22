//! The Master's personal tasks from the hub, as both apps word and order
//! them. Their days and times in the hub's zone stay with each app.

pub fn status_label(status: &str) -> &'static str {
    match status {
        "in_progress" => "In progress",
        "blocked" => "Blocked",
        "done" => "Done",
        "canceled" => "Canceled",
        _ => "Open",
    }
}

pub const PRIORITIES: [&str; 4] = ["low", "normal", "high", "urgent"];

/// A priority's rank, low to urgent; one the kit does not know is normal.
pub fn priority_rank(priority: &str) -> usize {
    PRIORITIES.iter().position(|p| *p == priority).unwrap_or(1)
}

pub fn priority_label(priority: &str) -> &'static str {
    ["Low", "Normal", "High", "Urgent"][priority_rank(priority)]
}

/// What ordering reads of a task: whether it is overdue now, when it next
/// matters (its deadline's end, else its start), its priority, and its title.
pub struct TaskKey<'a> {
    pub overdue: bool,
    pub due_ms: Option<i64>,
    pub priority: &'a str,
    pub title: &'a str,
}

/// The tasks' order: overdue first, then by deadline or start, then
/// priority, highest first, then title ignoring case; undated last.
pub fn order(tasks: &[TaskKey]) -> Vec<usize> {
    let mut indexes: Vec<usize> = (0..tasks.len()).collect();
    indexes.sort_by(|&a, &b| {
        let (a, b) = (&tasks[a], &tasks[b]);
        b.overdue
            .cmp(&a.overdue)
            .then_with(|| match (a.due_ms, b.due_ms) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| priority_rank(b.priority).cmp(&priority_rank(a.priority)))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    indexes
}

/// What the list reads of a task to file it: when its deadline passes and
/// its start (each in ms, the app having read the hub's zones), its snooze,
/// its priority, title, and first project.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Facts {
    pub deadline_end_ms: Option<i64>,
    pub start_ms: Option<i64>,
    pub snoozed_until_ms: Option<i64>,
    pub priority: String,
    pub title: String,
    pub project: Option<String>,
}

/// A section of the list: its label, the project it is (none: personal, when
/// `personal`), and its tasks by place.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Section {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub personal: bool,
    pub tasks: Vec<usize>,
}

/// The list's sections, each in [`order`]: Overdue, Today (due or starting
/// before `tomorrow_ms`, when the day ends in the hub's zone), then the rest:
/// every task (`by_project`) personal first and projects by name, one
/// project's Upcoming and Anytime; Snoozed last, though an overdue task never
/// rests. Empty sections go.
pub fn sections(tasks: &[Facts], now_ms: i64, tomorrow_ms: i64, by_project: bool) -> Vec<Section> {
    let overdue = |t: &Facts| t.deadline_end_ms.is_some_and(|end| end <= now_ms);
    let snoozed = |t: &Facts| !overdue(t) && t.snoozed_until_ms.is_some_and(|until| until > now_ms);
    let today = |t: &Facts| {
        !overdue(t)
            && !snoozed(t)
            && (t.deadline_end_ms.is_some_and(|end| end <= tomorrow_ms)
                || t.start_ms.is_some_and(|start| start < tomorrow_ms))
    };
    let rest = |t: &Facts| !overdue(t) && !snoozed(t) && !today(t);
    let dated = |t: &Facts| t.deadline_end_ms.is_some() || t.start_ms.is_some();
    let keys: Vec<TaskKey> = tasks
        .iter()
        .map(|t| TaskKey {
            overdue: overdue(t),
            due_ms: t.deadline_end_ms.or(t.start_ms),
            priority: &t.priority,
            title: &t.title,
        })
        .collect();
    let ordered = order(&keys);
    let section = |title: &str,
                   project: Option<&str>,
                   personal: bool,
                   keep: &dyn Fn(&Facts) -> bool| Section {
        title: title.to_owned(),
        project: project.map(str::to_owned),
        personal,
        tasks: ordered
            .iter()
            .copied()
            .filter(|&i| keep(&tasks[i]))
            .collect(),
    };
    let mut out = vec![
        section("Overdue", None, false, &overdue),
        section("Today", None, false, &today),
    ];
    if by_project {
        let mut projects: Vec<&str> = tasks
            .iter()
            .filter(|t| rest(t))
            .filter_map(|t| t.project.as_deref())
            .collect();
        // By name ignoring case; names that differ only in case each once.
        projects.sort_by(|x, y| x.to_lowercase().cmp(&y.to_lowercase()).then(x.cmp(y)));
        projects.dedup();
        out.push(section("Personal", None, true, &|t| {
            rest(t) && t.project.is_none()
        }));
        for name in projects {
            out.push(section(name, Some(name), false, &|t| {
                rest(t) && t.project.as_deref() == Some(name)
            }));
        }
    } else {
        out.push(section("Upcoming", None, false, &|t| rest(t) && dated(t)));
        out.push(section("Anytime", None, false, &|t| rest(t) && !dated(t)));
    }
    out.push(section("Snoozed", None, false, &snoozed));
    out.retain(|section| !section.tasks.is_empty());
    out
}

/// [`sections`] over JSON.
#[cfg_attr(feature = "ffi", uniffi::export)]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = taskSections))]
pub fn task_sections(tasks: &str, now_ms: f64, tomorrow_ms: f64, by_project: bool) -> String {
    let tasks: Vec<Facts> = serde_json::from_str(tasks).unwrap_or_default();
    serde_json::to_string(&sections(
        &tasks,
        now_ms as i64,
        tomorrow_ms as i64,
        by_project,
    ))
    .unwrap_or_else(|_| "[]".into())
}
