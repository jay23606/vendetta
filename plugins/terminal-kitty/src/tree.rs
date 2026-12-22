//! Kitty's `ls` as Vendetta's pane tree. Kitty has OS windows, tabs, and
//! windows; a project is a Kitty session, else the git project of a window's
//! folder, and an OS window adds nothing to the tree.
use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, path::Path};
use vendetta_terminal::{
    Pane, ProgramState, ProgramWait,
    program::{Record, Reporters},
};

/// The user variable naming the project of a window Vendetta launched.
pub const PROJECT_VAR: &str = "vendetta_project";
/// Set on a chooser running as an overlay, which is no pane of the tree.
pub const CHOOSER_VAR: &str = "vendetta_chooser";

#[derive(Debug, Deserialize)]
pub struct OsWindow {
    #[serde(default)]
    pub is_focused: bool,
    #[serde(default)]
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Deserialize)]
pub struct Tab {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub windows: Vec<Window>,
    /// The layout in use; `stack` shows one window, as tmux's zoom does.
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub enabled_layouts: Vec<String>,
    /// Its window groups, those of the layout first and in its order.
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub layout_state: LayoutState,
}

/// Windows in one place, each lying over the ones before it.
#[derive(Debug, Deserialize)]
pub struct Group {
    pub id: u64,
    pub windows: Vec<u64>,
    /// Set for a group docked at an edge, beside the layout.
    #[serde(default)]
    pub dock: Option<Dock>,
    /// The groups docked to this one.
    #[serde(default)]
    pub docks: Vec<u64>,
}

#[derive(Debug, Deserialize)]
pub struct Dock {
    /// What it is docked to: `window`, `tab`, or the OS window.
    #[serde(default)]
    pub scope: String,
}

#[derive(Debug, Default, Deserialize)]
pub struct LayoutState {
    #[serde(default)]
    pub all_windows: Option<WindowsState>,
}

#[derive(Debug, Deserialize)]
pub struct WindowsState {
    /// Its place in the tab's groups; negative while the tab has none.
    #[serde(default)]
    pub active_group_idx: Option<i64>,
}

/// Kitty's layout that shows one window of a tab at a time.
pub const STACK: &str = "stack";

impl Tab {
    /// Whether the tab shows one window alone.
    pub fn zoomed(&self) -> bool {
        self.layout == STACK
    }

    /// Whether window `id` is out of sight in this tab, stacked, behind
    /// another: only its active group and what is docked beside it show, and
    /// of a group only the last window. A chooser over a window leaves it in
    /// sight: it is that window's popup. False when Kitty does not say.
    pub fn behind(&self, id: u64) -> bool {
        let active = self.layout_state.all_windows.as_ref().and_then(|state| {
            self.groups
                .get(usize::try_from(state.active_group_idx?).ok()?)
        });
        let group = self.groups.iter().find(|group| group.windows.contains(&id));
        let (true, Some(active), Some(group)) = (self.zoomed(), active, group) else {
            return false;
        };
        let docked = |dock: &Dock| dock.scope != "window" || active.docks.contains(&group.id);
        let shows = group.id == active.id || group.dock.as_ref().is_some_and(docked);
        let chooser = |over: u64| {
            self.windows
                .iter()
                .any(|window| window.id == over && window.user_vars.contains_key(CHOOSER_VAR))
        };
        !shows
            || group
                .windows
                .iter()
                .rev()
                .take_while(|over| **over != id)
                .any(|over| !chooser(*over))
    }

    /// The first layout the tab may use besides stack, as Kitty names it.
    pub fn other_layout(&self) -> Option<&str> {
        self.enabled_layouts
            .iter()
            .map(String::as_str)
            .find(|layout| layout.split(':').next() != Some(STACK))
    }
}

#[derive(Debug, Deserialize)]
pub struct Window {
    pub id: u64,
    pub pid: u32,
    #[serde(default)]
    pub title: String,
    /// Its title was set over Kitty's control, which its program no longer changes.
    #[serde(default)]
    pub title_overridden: bool,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub is_focused: bool,
    #[serde(default)]
    pub columns: u16,
    #[serde(default)]
    pub lines: u16,
    #[serde(default)]
    pub last_focused_at: f64,
    #[serde(default)]
    pub session_name: String,
    #[serde(default)]
    pub user_vars: HashMap<String, String>,
    #[serde(default)]
    pub cmdline: Vec<String>,
    #[serde(default)]
    pub foreground_processes: Vec<Value>,
    /// Its OSC 7501 records (Kitty 0.50+), in the order they last changed.
    #[serde(default)]
    pub program_status: Vec<KittyRecord>,
}

/// A program status record as Kitty lists it.
#[derive(Debug, Deserialize)]
pub struct KittyRecord {
    #[serde(default)]
    pub id: String,
    pub state: ProgramState,
    #[serde(default)]
    pub kind: Option<ProgramWait>,
    #[serde(default)]
    pub progress: Option<u8>,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub msg: String,
}

impl KittyRecord {
    fn record(&self) -> Record {
        Record {
            id: self.id.clone(),
            state: self.state,
            kind: self.kind,
            progress: self.progress,
            app: self.app.clone(),
            title: self.title.clone(),
            msg: self.msg.clone(),
        }
    }
}

/// Who reported each pane's records, kept between listings.
static REPORTERS: std::sync::LazyLock<Reporters> = std::sync::LazyLock::new(Reporters::default);

impl Window {
    /// The name of what runs in front: Kitty's list when it has one, which it
    /// lacks for a few programs, else the window's own command.
    pub fn command(&self) -> String {
        let front = self
            .foreground_processes
            .iter()
            .max_by_key(|process| process["pid"].as_u64().unwrap_or(0))
            .and_then(|process| process["cmdline"][0].as_str());
        let command = front.or(self.cmdline.first().map(String::as_str));
        command
            .and_then(|command| command.rsplit('/').next())
            .unwrap_or_default()
            .to_owned()
    }

    /// The project this window belongs to.
    pub fn project(&self) -> String {
        match self.user_vars.get(PROJECT_VAR) {
            Some(project) if !project.is_empty() => project.clone(),
            _ if !self.session_name.is_empty() => self.session_name.clone(),
            _ => project_of(&self.cwd),
        }
    }
}

/// The git project of a folder, else the folder's name.
pub fn project_of(cwd: &str) -> String {
    let path = Path::new(cwd);
    let root = path
        .ancestors()
        .find(|ancestor| ancestor.join(".git").exists())
        .unwrap_or(path);
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| cwd.to_owned())
}

/// A session ID any project name fits in: targets split on `:` and `.`.
pub fn session_id(project: &str) -> String {
    let mut id = String::from("$k");
    for byte in project.bytes() {
        id.push_str(&format!("{byte:02x}"));
    }
    id
}

pub fn pane_id(instance: u32, window: u64) -> String {
    format!("%k{instance}_{window}")
}

pub fn tab_id(instance: u32, tab: u64) -> String {
    format!("@k{instance}_{tab}")
}

/// The Kitty ID in a pane or tab ID of `instance`.
pub fn kitty_id(id: &str, instance: u32) -> Result<u64> {
    let (owner, kitty) = id
        .get(2..)
        .and_then(|rest| rest.split_once('_'))
        .context("Invalid Kitty target")?;
    anyhow::ensure!(
        owner.parse::<u32>().ok() == Some(instance),
        "This belongs to another Kitty"
    );
    Ok(kitty.parse()?)
}

/// The tree of one Kitty process.
pub fn panes(server: &str, instance: u32, listing: &[OsWindow]) -> Vec<Pane> {
    let mut panes = Vec::new();
    for os_window in listing {
        for (tab_index, tab) in os_window.tabs.iter().enumerate() {
            for (index, window) in tab.windows.iter().enumerate() {
                if window.user_vars.contains_key(CHOOSER_VAR) {
                    continue;
                }
                let project = window.project();
                let id = pane_id(instance, window.id);
                let records = window
                    .program_status
                    .iter()
                    .map(KittyRecord::record)
                    .collect();
                let program = REPORTERS.status(&id, window.pid, records);
                panes.push(Pane {
                    server: server.to_owned(),
                    session: session_id(&project),
                    session_name: project.clone(),
                    managed_project: window
                        .user_vars
                        .contains_key(PROJECT_VAR)
                        .then(|| project.clone()),
                    attached: os_window.is_focused,
                    activity: window.last_focused_at as u64,
                    window: tab_id(instance, tab.id),
                    window_index: tab_index as u32,
                    window_name: tab.title.clone(),
                    window_active: tab.is_active,
                    id,
                    index: index as u32,
                    active: window.is_active,
                    pid: window.pid,
                    command: window.command(),
                    title: window.title.clone(),
                    title_fixed: window.title_overridden,
                    cwd: window.cwd.clone(),
                    dead: false,
                    program,
                    agents: Vec::new(),
                });
            }
        }
    }
    panes
}

/// The rows of `get-text --add-wrap-markers` output, a line each: every row
/// ends in `\r`, and one the next goes on from in nothing else.
pub fn rows(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Where the cursor is in `get-text --add-cursor` output, which ends in the
/// cursor's own escape codes, and the text without them.
pub fn split_cursor(text: &str) -> (&str, u16, u16, bool) {
    // Kitty appends `\x1b[?25h` or `\x1b[?25l`, `\x1b[ROW;COLH`, and a shape.
    let Some(mark) = text.rfind("\x1b[?25") else {
        return (text, 0, 0, false);
    };
    let tail = &text[mark..];
    let visible = tail.starts_with("\x1b[?25h");
    let position = tail
        .find("\x1b[")
        .and_then(|_| tail[6..].strip_prefix("\x1b["))
        .and_then(|rest| rest.split_once('H'))
        .and_then(|(place, _)| place.split_once(';'))
        .and_then(|(row, column)| Some((row.parse::<u16>().ok()?, column.parse::<u16>().ok()?)));
    let (row, column) = position.unwrap_or((1, 1));
    (
        &text[..mark],
        column.saturating_sub(1),
        row.saturating_sub(1),
        visible,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn listing() -> Vec<OsWindow> {
        serde_json::from_value(json!([{
            "is_focused": true,
            "tabs": [{
                "id": 2,
                "title": "Agents",
                "is_active": true,
                "windows": [
                    {"id": 7, "pid": 70, "title": "claude", "cwd": "/tmp", "is_active": true,
                     "user_vars": {"vendetta_project": "site"}, "cmdline": ["/bin/fish"],
                     "foreground_processes": [{"pid": 71, "cmdline": ["/usr/bin/claude", "--x"]}],
                     "last_focused_at": 12.5},
                    {"id": 8, "pid": 80, "title": "chooser", "cwd": "/tmp",
                     "user_vars": {"vendetta_chooser": "1"}, "cmdline": ["vendetta"]},
                    {"id": 9, "pid": 90, "title": "shell", "cwd": "/", "session_name": "work",
                     "cmdline": ["/bin/fish"],
                     "program_status": [
                        {"id": "", "state": "working", "kind": null, "progress": null,
                         "app": "brew", "title": "", "msg": ""},
                        {"id": "job", "state": "blocked", "kind": "question", "progress": 5,
                         "app": "brew", "title": "Upgrade", "msg": "Continue?"}
                     ]}
                ]
            }]
        }]))
        .unwrap()
    }

    #[test]
    fn a_stacked_tab_is_zoomed_and_has_another_layout() {
        let tab: Tab = serde_json::from_value(json!({
            "id": 2, "layout": "stack", "enabled_layouts": ["stack", "tall:bias=60", "fat"]
        }))
        .unwrap();
        assert!(tab.zoomed());
        assert_eq!(tab.other_layout(), Some("tall:bias=60"));
        let only: Tab = serde_json::from_value(
            json!({"id": 3, "layout": "stack", "enabled_layouts": ["stack"]}),
        )
        .unwrap();
        assert_eq!(only.other_layout(), None);
        assert!(!listing()[0].tabs[0].zoomed());
    }

    /// The windows of 1 to 5 out of sight in a tab laid out as `layout`, its
    /// active group the `active`th: 1 and 2 beside each other, 3 over 2,
    /// 4 docked to 2's group, 5 to the tab. 3 is a chooser when `chooser`.
    fn behind(layout: &str, active: i64, chooser: bool) -> Vec<u64> {
        let variables = if chooser {
            json!({"vendetta_chooser": "1"})
        } else {
            json!({})
        };
        let tab: Tab = serde_json::from_value(json!({
            "id": 2, "layout": layout,
            "windows": [{"id": 1, "pid": 10}, {"id": 2, "pid": 20},
                {"id": 3, "pid": 30, "user_vars": variables},
                {"id": 4, "pid": 40}, {"id": 5, "pid": 50}],
            "groups": [{"id": 1, "windows": [1]}, {"id": 2, "windows": [2, 3], "docks": [3]},
                {"id": 3, "windows": [4], "dock": {"edge": "bottom", "scope": "window"}},
                {"id": 4, "windows": [5], "dock": {"edge": "top", "scope": "tab"}}],
            "layout_state": {"all_windows": {"active_group_idx": active}}
        }))
        .unwrap();
        (1..=5).filter(|id| tab.behind(*id)).collect()
    }

    #[test]
    fn a_stacked_tab_shows_its_active_group_and_what_a_chooser_lies_over() {
        assert_eq!(behind("stack", 0, false), [2, 3, 4]);
        // Behind what lies over it, but not behind a chooser.
        assert_eq!(behind("stack", 1, false), [1, 2]);
        assert_eq!(behind("stack", 1, true), [1]);
        // Another layout lays every window out.
        assert_eq!(behind("tall", 0, false), [0; 0]);
        // A Kitty that does not say which group is active.
        assert_eq!(behind("stack", 9, false), [0; 0]);
        assert_eq!(behind("stack", -1, false), [0; 0]);
        assert!(!listing()[0].tabs[0].behind(9));
    }

    #[test]
    fn windows_become_panes_and_a_chooser_stays_out() {
        let panes = panes("kitty:/k,1,2,3", 1, &listing());
        assert_eq!(panes.len(), 2);
        assert_eq!(panes[0].id, "%k1_7");
        assert_eq!(panes[0].window, "@k1_2");
        assert_eq!(panes[0].project(), "site");
        assert_eq!(panes[0].managed_project.as_deref(), Some("site"));
        assert_eq!(panes[0].command, "claude");
        assert_eq!(panes[0].activity, 12);
        assert_eq!(panes[1].project(), "work");
        assert_eq!(panes[1].managed_project, None);
        assert_eq!(panes[1].command, "fish");
        assert_eq!(panes[0].program, None);
        let program = panes[1].program.as_ref().unwrap();
        assert_eq!(program.state, ProgramState::Blocked);
        assert_eq!(program.kind, Some(ProgramWait::Question));
        assert_eq!(
            (program.app.as_str(), program.msg.as_str()),
            ("brew", "Continue?")
        );
        assert_eq!(
            panes[0].location().target,
            format!("{}:@k1_2.%k1_7", session_id("site"))
        );
    }

    #[test]
    fn ids_belong_to_their_kitty() {
        assert_eq!(kitty_id("%k12_7", 12).unwrap(), 7);
        assert_eq!(kitty_id("@k12_3", 12).unwrap(), 3);
        assert!(kitty_id("%k13_7", 12).is_err());
        assert!(kitty_id("%7", 12).is_err());
    }

    #[test]
    fn session_ids_survive_any_project_name() {
        let id = session_id("a:b.c");
        assert!(!id.contains(':') && !id.contains('.'));
    }

    #[test]
    fn a_project_is_its_git_root_or_folder() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("site");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        assert_eq!(project_of(root.join("src/deep").to_str().unwrap()), "site");
        let plain = directory.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(project_of(plain.to_str().unwrap()), "plain");
    }

    #[test]
    fn a_row_the_next_goes_on_from_is_a_line_of_its_own() {
        assert_eq!(rows("one\r\nlong li\rne\r\n\r\n"), "one\nlong li\nne\n\n");
    }

    #[test]
    fn the_cursor_comes_off_the_text() {
        let (text, x, y, visible) = split_cursor("one\ntwo\n\x1b[?25h\x1b[2;4H\x1b[1 q");
        assert_eq!(text, "one\ntwo\n");
        assert_eq!((x, y, visible), (3, 1, true));
        let (_, _, _, hidden) = split_cursor("x\x1b[?25l\x1b[1;1H");
        assert!(!hidden);
        assert_eq!(split_cursor("plain"), ("plain", 0, 0, false));
    }
}
