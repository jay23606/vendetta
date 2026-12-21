//! Plugin-page route parsing, node capability checks, colours, states, and time formatting.

use crate::dialog::{BLUE, GREEN, MUTED, RED, YELLOW};
use crate::ui::Shown;
use chrono::{DateTime, Datelike, Local, Utc};
use ratatui::{prelude::*, widgets::Widget};
use serde_json::Value;
use std::collections::BTreeMap;
use vendetta_kit::ui::Page;
use vendetta_ui_common::icons::{Icon, IconSet};

pub(super) fn render(buf: &mut Buffer, widget: impl Widget, area: Rect) {
    widget.render(area.intersection(buf.area), buf);
}

/// Below this width a page draws narrow: one lane at a time, `show: narrow`.
pub(crate) const NARROW_BELOW: u16 = 100;

const KINDS: &[&str] = &[
    "stack",
    "lanes",
    "lane",
    "list",
    "grid",
    "sections",
    "section",
    "tabs",
    "tab",
    "header",
    "text",
    "badge",
    "button",
    "row",
    "notice",
    "filter_bar",
    "empty",
    "agent",
    "usage",
    "segmented",
    "picker",
    "file_tree",
    "diff_file",
    "diff_hunk",
    "thread",
    "toggle_row",
    "meter",
    "sparkline",
    "table",
];

/// The app pages a `navigate` may open here.
const ROUTES: &[&str] = &[
    "new_agent",
    "forward",
    "schedules",
    "schedule",
    "tasks",
    "task",
    "project",
    "home",
    "chat",
    "terminal",
    "settings",
    "plugin_page",
];

pub(super) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// What a click does, as this client follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum On {
    Page(String),
    Navigate(Route),
    Action,
    Filter(BTreeMap<String, Vec<String>>),
    /// An https page outside the chooser.
    Url(String),
    /// Text for the clipboard.
    Copy(String),
}

/// An app page a `navigate` names, as the chooser opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// The launch dialog, in `project`, its first message `draft`.
    NewAgent {
        project: Option<String>,
        draft: Option<String>,
    },
    /// An agent the owner picks, its message `draft` to finish.
    Forward(String),
    Schedules,
    Schedule(String),
    Tasks,
    Task(String),
    Project {
        name: String,
        person: Option<String>,
    },
    Home,
    /// A chat of the apps, by its topic: here, its agent's pane.
    Chat(String),
    /// The chat of the node's own `chat_key` (a conversation), which only
    /// the apps get as a topic: here, its agent's pane.
    NodeChat,
    /// A pages-folder page by name: a terminal cannot draw it, so its web
    /// link opens in the browser.
    PageView {
        page: String,
        preview: bool,
    },
    Terminal(String),
    Settings,
    /// Another plugin's page, opened as its `nav` entry opens it.
    PluginPage {
        plugin: String,
        page: String,
    },
}

/// An `on` this client can follow, or none.
pub(crate) fn on(value: &Value) -> Option<On> {
    let object = value.as_object()?;
    if let Some(page) = object.get("page").and_then(Value::as_str) {
        return Some(On::Page(page.to_owned()));
    }
    if object.contains_key("action") {
        return Some(On::Action);
    }
    if let Some(copy) = object.get("copy").and_then(Value::as_str) {
        return (!copy.is_empty()).then(|| On::Copy(copy.to_owned()));
    }
    if let Some(url) = object.get("url").and_then(Value::as_str) {
        return url.starts_with("https://").then(|| On::Url(url.to_owned()));
    }
    if let Some(filter) = object.get("filter").and_then(Value::as_object) {
        return Some(On::Filter(
            filter
                .iter()
                .map(|(facet, values)| {
                    (facet.clone(), strings(values).map(str::to_owned).collect())
                })
                .collect(),
        ));
    }
    let (name, args) = object.get("navigate")?.as_object()?.iter().next()?;
    let field = |field: &str| args[field].as_str().map(str::to_owned);
    Some(On::Navigate(match name.as_str() {
        "new_agent" => Route::NewAgent {
            project: field("project"),
            draft: field("draft"),
        },
        "forward" => Route::Forward(field("draft")?),
        "schedules" => Route::Schedules,
        "schedule" => Route::Schedule(field("id")?),
        "tasks" => Route::Tasks,
        "task" => Route::Task(field("id")?),
        "project" => Route::Project {
            name: field("name")?,
            person: field("person"),
        },
        "home" => Route::Home,
        "chat" => match field("topic") {
            Some(topic) => Route::Chat(topic),
            None => Route::NodeChat,
        },
        "page_view" => {
            let view = vendetta_kit::ui::page_view(&serde_json::json!({"page_view": args}))?;
            Route::PageView {
                page: view.page,
                preview: view.preview,
            }
        }
        "terminal" => Route::Terminal(field("topic")?),
        "settings" => Route::Settings,
        "plugin_page" => Route::PluginPage {
            plugin: field("plugin").filter(|plugin| !plugin.is_empty())?,
            page: field("page").filter(|page| !page.is_empty())?,
        },
        _ => return None,
    }))
}

/// Whether this client draws a node: a known kind, and an `on` it can
/// follow when it has one.
pub(crate) fn drawable(node: &Value) -> bool {
    let kind = text(&node["kind"]);
    if !KINDS.contains(&kind) {
        return false;
    }
    match node.get("on") {
        Some(value) if !value.is_null() => {
            on(value).is_some()
                || value["navigate"]
                    .as_object()
                    .and_then(|navigate| navigate.keys().next())
                    .is_some_and(|route| ROUTES.contains(&route.as_str()))
        }
        _ => true,
    }
}

/// A page that marks a node this client cannot draw `required`.
pub(crate) fn needs_update(page: &Page) -> bool {
    page.nodes
        .values()
        .any(|node| node["required"] == true && !drawable(node))
}

/// A project's colour: hue `45 + 30 × color` degrees, as light as the
/// chooser's other accents.
pub(crate) fn project_color(color: u8) -> Color {
    hsl(f64::from((45 + 30 * u32::from(color)) % 360), 0.7, 0.74)
}

fn hsl(hue: f64, saturation: f64, lightness: f64) -> Color {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue.rem_euclid(360.0) / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u8 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let base = lightness - chroma / 2.0;
    let channel = |value: f64| ((value + base) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color::Rgb(channel(r), channel(g), channel(b))
}

pub(super) fn tone(value: &Value) -> Option<Color> {
    Some(match value.as_str()? {
        "ask" => YELLOW,
        "alarm" => RED,
        "ok" => GREEN,
        "accent" => BLUE,
        "muted" => MUTED,
        _ => return None,
    })
}

/// An overview state's glyph state; `team_working`, an idle manager whose
/// tree works, the team glyph in the running colour.
pub(crate) fn state(name: &str) -> Option<Shown> {
    Some(match name {
        "running" | "starting" => Shown::Running,
        "team_working" => Shown::TeamWorking,
        "question" => Shown::Input,
        "approval" => Shown::Approval,
        "idle" => Shown::Idle,
        "unknown" => Shown::Unknown,
        _ => return None,
    })
}

pub(crate) fn state_color(state: Option<Shown>) -> Color {
    state.map_or(MUTED, Shown::color)
}

/// A state's glyph, the exited one for none.
pub(super) fn state_icon(state: Option<Shown>, icons: &IconSet) -> &'static str {
    state.map_or(icons.get(Icon::Exited), |state| state.icon(icons))
}

/// How long ago, briefly.
/// Since when an agent card's age counts: a running turn from when the worker
/// says it began, as the apps' working line does; else its state's last change.
pub(crate) fn agent_since(agent: &Value) -> i64 {
    agent["turn_started_ms"]
        .as_i64()
        .filter(|_| agent["state"] == "running")
        .or_else(|| agent["updated_ms"].as_i64())
        .unwrap_or_default()
}

pub(crate) fn ago(ms: i64, now: DateTime<Utc>) -> String {
    if ms <= 0 {
        return String::new();
    }
    let seconds = (now.timestamp_millis() - ms).max(0) / 1000;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

/// A local time: the hour today, else its day too; an all-day time its day.
pub(crate) fn when(ms: i64, all_day: bool, now: DateTime<Utc>) -> String {
    let Some(at) = DateTime::from_timestamp_millis(ms) else {
        return String::new();
    };
    let local = at.with_timezone(&Local);
    let today = now.with_timezone(&Local).date_naive();
    let days = (local.date_naive() - today).num_days();
    let day = match days {
        0 if all_day => "today".to_owned(),
        0 => String::new(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        2..=6 => local.format("%a").to_string(),
        _ if local.year() == today.year() => local.format("%a %-d %b").to_string(),
        _ => local.format("%-d %b %Y").to_string(),
    };
    match (all_day, day.is_empty()) {
        (true, _) => day,
        (false, true) => local.format("%H:%M").to_string(),
        (false, false) => format!("{day} {}", local.format("%H:%M")),
    }
}
