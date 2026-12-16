//! The overview's times as plugin pages show them: when a run comes up and
//! when a task of today is due. Calendar days come from the zone's offsets
//! the app passes (milliseconds east of UTC at each instant); named zones
//! stay with the apps.
use crate::clock::civil_from_days;

const DAY_MS: i64 = 86_400_000;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sept", "Oct", "Nov", "Dec",
];

/// An instant as its zone's calendar reads it.
struct Local {
    day: i64,
    year: i64,
    month: i64,
    date: i64,
    minutes: i64,
}

fn local(ms: i64, offset_ms: i64) -> Local {
    let shifted = ms + offset_ms;
    let day = shifted.div_euclid(DAY_MS);
    let (year, month, date) = civil_from_days(day);
    Local {
        day,
        year,
        month,
        date,
        minutes: shifted.rem_euclid(DAY_MS) / 60_000,
    }
}

impl Local {
    fn time(&self) -> String {
        format!("{:02}:{:02}", self.minutes / 60, self.minutes % 60)
    }
    fn weekday(&self) -> &'static str {
        WEEKDAYS[(self.day + 4).rem_euclid(7) as usize]
    }
    fn month(&self) -> &'static str {
        MONTHS[(self.month - 1) as usize]
    }
}

/// A coming time: the hour today, else its day too, and how soon.
pub fn when(ms: i64, now_ms: i64, offset_ms: i64, now_offset_ms: i64) -> String {
    let (at, now) = (local(ms, offset_ms), local(now_ms, now_offset_ms));
    let days = at.day - now.day;
    // A weekday names a day only within the coming week.
    let day = match days {
        0 => String::new(),
        1 => "tomorrow ".into(),
        2..=6 => format!("{} ", at.weekday()),
        _ if at.year == now.year => format!("{} {} {} ", at.weekday(), at.date, at.month()),
        _ => format!("{} {} {} ", at.date, at.month(), at.year),
    };
    let minutes = ((ms - now_ms) / 60_000).max(0);
    let soon = match minutes {
        0 => " · now".to_owned(),
        1..60 => format!(" · in {minutes}m"),
        60..1440 => format!(" · in {}h", minutes / 60),
        _ => String::new(),
    };
    format!("{day}{}{soon}", at.time())
}

/// What a task says of when it is due.
#[derive(Clone, Copy, Debug)]
pub struct Due {
    pub overdue: bool,
    pub deadline: bool,
    pub all_day: bool,
    pub due_ms: Option<i64>,
}

/// When a task of today is due: overdue, since its passed start, a time, or
/// the whole day.
pub fn task_due(task: Due, now_ms: i64, offset_ms: i64, now_offset_ms: i64) -> String {
    if task.overdue {
        return "overdue".into();
    }
    let Some(ms) = task.due_ms else {
        return "today".into();
    };
    let due = local(ms, offset_ms);
    if !task.deadline && due.day < local(now_ms, now_offset_ms).day {
        return format!("since {} {}", due.date, due.month());
    }
    if task.all_day {
        "today".into()
    } else {
        due.time()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn overview_times_match_the_fixture() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../fixtures/kit/overview.json")).unwrap();
        let int = |v: &Value| v.as_i64().unwrap_or(0);
        for case in cases["when"].as_array().unwrap() {
            let said = when(
                int(&case["ms"]),
                int(&case["now"]),
                int(&case["offset"]),
                int(&case["nowOffset"]),
            );
            assert_eq!(said, case["text"].as_str().unwrap(), "{case}");
        }
        for case in cases["due"].as_array().unwrap() {
            let task = &case["task"];
            let due = Due {
                overdue: task["overdue"].as_bool().unwrap(),
                deadline: task["deadline"].as_bool().unwrap(),
                all_day: task["all_day"].as_bool().unwrap(),
                due_ms: task["due_ms"].as_i64(),
            };
            let said = task_due(
                due,
                int(&case["now"]),
                int(&case["offset"]),
                int(&case["nowOffset"]),
            );
            assert_eq!(said, case["text"].as_str().unwrap(), "{case}");
        }
    }
}
