//! The Master's personal tasks from the hub, as both apps word and order
//! them. Their days and times in the hub's zone stay with each app.

pub fn status_label(status: &str) -> &'static str {
    match status {
        "in_progress" => "In Progress",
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

/// The list's sections at `now_ms`, each in [`order`]. Every task (`by_project`):
/// personal first, then projects by name, snoozed ones apart at the end. One
/// project's: Overdue, Upcoming (Later after overdue ones), Anytime, Snoozed.
/// Empty sections go.
pub fn sections(tasks: &[Facts], now_ms: i64, by_project: bool) -> Vec<Section> {
    let overdue = |t: &Facts| t.deadline_end_ms.is_some_and(|end| end <= now_ms);
    let snoozed = |t: &Facts| t.snoozed_until_ms.is_some_and(|until| until > now_ms);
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
    let pick = |keep: &dyn Fn(&Facts) -> bool| -> Vec<usize> {
        ordered
            .iter()
            .copied()
            .filter(|&i| keep(&tasks[i]))
            .collect()
    };
    let section =
        |title: &str, project: Option<String>, personal: bool, tasks: Vec<usize>| Section {
            title: title.to_owned(),
            project,
            personal,
            tasks,
        };
    let resting = pick(&|t| snoozed(t) && !overdue(t));
    let mut out = Vec::new();
    if by_project {
        let awake = pick(&|t| !snoozed(t) || overdue(t));
        let mut projects: Vec<&str> = awake
            .iter()
            .filter_map(|&i| tasks[i].project.as_deref())
            .collect();
        // By name ignoring case; names that differ only in case each once.
        projects.sort_by(|x, y| x.to_lowercase().cmp(&y.to_lowercase()).then(x.cmp(y)));
        projects.dedup();
        out.push(section(
            "Personal",
            None,
            true,
            awake
                .iter()
                .copied()
                .filter(|&i| tasks[i].project.is_none())
                .collect(),
        ));
        for name in projects {
            let mine = awake
                .iter()
                .copied()
                .filter(|&i| tasks[i].project.as_deref() == Some(name))
                .collect();
            out.push(section(name, Some(name.to_owned()), false, mine));
        }
    } else {
        let late = pick(&|t| overdue(t));
        let dated = pick(&|t| {
            !overdue(t) && !snoozed(t) && (t.deadline_end_ms.is_some() || t.start_ms.is_some())
        });
        let anytime = pick(&|t| !snoozed(t) && t.deadline_end_ms.is_none() && t.start_ms.is_none());
        let later = if late.is_empty() { "Upcoming" } else { "Later" };
        out.push(section("Overdue", None, false, late));
        out.push(section(later, None, false, dated));
        out.push(section("Anytime", None, false, anytime));
    }
    out.push(section("Snoozed", None, false, resting));
    out.retain(|section| !section.tasks.is_empty());
    out
}

/// [`sections`] over JSON.
#[cfg_attr(feature = "ffi", uniffi::export)]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = taskSections))]
pub fn task_sections(tasks: &str, now_ms: f64, by_project: bool) -> String {
    let tasks: Vec<Facts> = serde_json::from_str(tasks).unwrap_or_default();
    serde_json::to_string(&sections(&tasks, now_ms as i64, by_project))
        .unwrap_or_else(|_| "[]".into())
}
