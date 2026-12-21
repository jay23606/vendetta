//! Display formatting, grouping, timing parsing, and worker RPC helpers for schedules.

use crate::dialog::{FG, GREEN, MUTED, RED, YELLOW};
use chrono::{DateTime, Local, Utc};
use ratatui::prelude::Color;
use serde_json::Value;
use vendetta_protocol::rpc::schedules as rpc;
use vendetta_schedule::{self as scheduling, Record, Schedule};

/// What the When field takes for a schedule with no time of its own.
pub(super) const ON_DEMAND_TEXT: &str = "on demand";
pub(super) const ON_DEMAND: &str = "On demand: Run now, or a webhook";

/// Marks a schedule a project's `vendetta.toml` declares.
pub(super) const FILE_MARK: &str = "≡";

/// What the schedules screen asks the worker.
#[derive(Debug)]
pub(super) enum Command {
    Add(rpc::ScheduleConfig),
    Update(rpc::ScheduleConfig),
    Enable {
        id: String,
        acknowledge_uncertain: bool,
    },
    Disable {
        id: String,
    },
    Remove {
        id: String,
    },
    RunNow {
        id: String,
    },
    Start,
    Stop,
}

pub(super) enum Confirmation {
    Recover(String),
    Remove(String),
    RunNow(String),
    Start,
    Stop,
}

impl Confirmation {
    pub(super) fn command(self) -> Command {
        match self {
            Self::Recover(id) => Command::Enable {
                id,
                acknowledge_uncertain: true,
            },
            Self::Remove(id) => Command::Remove { id },
            Self::RunNow(id) => Command::RunNow { id },
            Self::Start => Command::Start,
            Self::Stop => Command::Stop,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::Recover(_) => "Acknowledge and enable?",
            Self::Remove(_) => "Delete this schedule?",
            Self::RunNow(_) => "Run now?",
            Self::Start => "Start the worker?",
            Self::Stop => "Stop the worker?",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Group {
    Attention,
    Active,
    Off,
    Finished,
}

impl Group {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Attention => "Needs your check",
            Self::Active => "Active",
            Self::Off => "Paused",
            Self::Finished => "Finished",
        }
    }
}

pub(super) fn group(record: &Record, now: DateTime<Utc>) -> Group {
    if record.recovery_needed {
        Group::Attention
    } else if vendetta_schedule::finished(record, now) {
        Group::Finished
    } else if record.schedule.enabled {
        Group::Active
    } else {
        Group::Off
    }
}

/// Schedules in display order: grouped, then by name.
pub(super) fn ordered(records: &[Record], now: DateTime<Utc>) -> Vec<(Group, &Record)> {
    let mut list: Vec<_> = records.iter().map(|r| (group(r, now), r)).collect();
    list.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.schedule.id.cmp(&b.1.schedule.id))
    });
    list
}

/// The worker's schedule tool for a command, with the confirmed configuration
/// it must still match. Optional fields are omitted, never null.
pub(super) fn tool(
    command: Command,
    expected: Option<&Schedule>,
) -> anyhow::Result<(&'static str, Value)> {
    let (method, mut params) = match command {
        Command::Add(config) => typed(rpc::CreateSchedule(config))?,
        Command::Update(config) => typed(rpc::UpdateSchedule(config))?,
        Command::Enable {
            id,
            acknowledge_uncertain,
        } => typed(rpc::EnableSchedule {
            id,
            acknowledge_uncertain,
            expected: None,
        })?,
        Command::Disable { id } => typed(rpc::DisableSchedule { id, expected: None })?,
        Command::Remove { id } => typed(rpc::DeleteSchedule { id, expected: None })?,
        Command::RunNow { id } => typed(rpc::RunSchedule { id, expected: None })?,
        Command::Start => typed(rpc::StartScheduler {})?,
        Command::Stop => typed(rpc::StopScheduler {})?,
    };
    if let Some(expected) = expected {
        params["expected"] = serde_json::to_value(expected)?;
    }
    Ok((method, params))
}

/// A typed request as its method and arguments.
fn typed<R: vendetta_protocol::rpc::Request>(request: R) -> anyhow::Result<(&'static str, Value)> {
    Ok((R::METHOD, request.params()?))
}

/// A run status in words, as the apps word it, and its colour; a sent prompt
/// is not the agent finishing the work.
pub(super) fn run_label(status: &str) -> (String, Color) {
    let color = match status {
        "succeeded" | "submitted" => GREEN,
        "failed" => RED,
        "uncertain" => YELLOW,
        "suppressed" | "" => MUTED,
        _ => FG,
    };
    match status {
        "" => ("Unknown".into(), color),
        status => (vendetta_kit::schedules::run_label(status), color),
    }
}

/// A five-field cron in words, as the apps word it; an uncommon one as cron.
pub(crate) fn cron_words(cron: &str) -> String {
    match vendetta_kit::files::cron_words(cron) {
        words if words == "On cron" => format!("cron {cron}"),
        words => words,
    }
}

/// A local time, relative to today where that reads better.
pub(super) fn when(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    let today = Local::now().date_naive();
    let date = local.date_naive();
    let time = local.format("%H:%M");
    match (date - today).num_days() {
        0 => format!("today {time}"),
        1 => format!("tomorrow {time}"),
        -1 => format!("yesterday {time}"),
        _ if local.format("%Y").to_string() == today.format("%Y").to_string() => {
            format!("{} {time}", local.format("%a %-d %b"))
        }
        _ => format!("{} {time}", local.format("%a %-d %b %Y")),
    }
}

/// The timing of a schedule in words.
pub(super) fn timing(schedule: &Schedule) -> String {
    if schedule.at.is_none() && schedule.cron.is_none() {
        return ON_DEMAND.into();
    }
    if let Some(at) = &schedule.at {
        return match scheduling::parse_at(at) {
            Ok(at) => format!("Once, {}", when(at)),
            Err(_) => format!("Once at {at}"),
        };
    }
    let cron = schedule.cron.as_deref().unwrap_or("invalid timing");
    let words = cron_words(cron);
    format!(
        "{words} ({})",
        schedule.timezone.as_deref().unwrap_or("UTC")
    )
}

/// Splits the editor's timing text: `at <RFC 3339>`, five cron fields and an
/// optional sixth word naming the zone, or `on demand`, which is neither.
pub(super) fn split_timing(timing: &str) -> (Option<String>, Option<String>, Option<String>) {
    let timing = timing.trim();
    if timing.eq_ignore_ascii_case(ON_DEMAND_TEXT) {
        return (None, None, None);
    }
    if let Some(at) = timing.strip_prefix("at ") {
        return (None, Some(at.trim().to_owned()), None);
    }
    let words: Vec<_> = timing.split_whitespace().collect();
    match words.split_at_checked(5) {
        Some((fields, [zone])) => (Some(fields.join(" ")), None, Some((*zone).to_owned())),
        _ => (Some(timing.to_owned()), None, None),
    }
}

/// Where a file schedule comes from, and how to change it.
pub(super) fn file_note(source: &scheduling::Source) -> String {
    format!(
        "From {}/vendetta.toml ({}): edit the file to change or remove it; pause and run now stay here.",
        source.folder.trim_end_matches('/'),
        source.id
    )
}

pub(crate) fn row_label(record: &Record) -> String {
    let when = match (&record.schedule.at, &record.schedule.cron) {
        (Some(at), _) => format!("once {} · {at}", record.schedule.id),
        (None, None) => format!("{ON_DEMAND_TEXT} {}", record.schedule.id),
        (None, Some(cron)) => format!(
            "cron {} · {cron} {}",
            record.schedule.id,
            record.schedule.timezone.as_deref().unwrap_or("UTC")
        ),
    };
    format!(
        "{when}{} · {} · {}",
        if record.schedule.source.is_some() {
            format!(" {FILE_MARK}")
        } else {
            String::new()
        },
        if record.recovery_needed {
            "RECOVERY"
        } else if vendetta_schedule::completed(record) {
            "completed"
        } else if record.schedule.enabled {
            "enabled"
        } else {
            "paused"
        },
        record
            .last_outcome
            .as_ref()
            .map_or("never run", |o| o.status.as_str())
    )
}

/// The providers a schedule's target can name, as the kit says for the
/// apps; resuming one conversation is the kit's `session`.
pub(super) fn target_providers(mode: &str) -> Vec<String> {
    let listed = crate::harnesses::with(serde_json::to_string).unwrap_or_default();
    let target = if mode == "existing" { "session" } else { mode };
    vendetta_kit::schedules::target_providers(&vendetta_kit::harnesses::read(&listed), target)
}
