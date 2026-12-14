//! Counters of the worker's costliest repeated reads, logged as rates once a
//! minute while any moved: what a burst of events makes the worker do.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Count {
    /// The list order recomputed.
    ListOrder,
    /// The list order read one of its listings: its own or the fleet's,
    /// agents or history.
    ListOrderRead(&'static str),
    /// This worker asked the fleet, through the coordinator, for a listing.
    Asked(&'static str),
    /// This worker answered a call relayed by the coordinator for another worker.
    Answered(&'static str),
    /// A listing reused the fleet's answer kept since its last change.
    Kept(&'static str),
}

impl Count {
    fn label(&self) -> String {
        match self {
            Self::ListOrder => "list order recomputed".into(),
            Self::ListOrderRead(what) => format!("list order read {what}"),
            Self::Asked(method) => format!("asked the fleet {method}"),
            Self::Answered(method) => format!("answered the fleet {method}"),
            Self::Kept(method) => format!("reused the fleet {method}"),
        }
    }
}

/// How often the counts are logged; `VENDETTA_TEST_LOAD_LOG_MS` for an owned test worker.
pub(crate) fn every() -> Duration {
    vendetta_protocol::timer("LOAD_LOG", Duration::from_secs(60))
}

vendetta_instance::instance_local! {
    /// The counts since they were last logged, and when that was.
    static COUNTS: Mutex<(BTreeMap<Count, u64>, Option<Instant>)> =
        Mutex::new((BTreeMap::new(), None));
}

/// Counts one of `count`.
pub(crate) fn count(count: Count) {
    *COUNTS.lock().unwrap().0.entry(count).or_default() += 1;
}

/// The methods whose relayed calls are counted: a fixed name each, so a
/// count never allocates.
pub(crate) fn method(name: &str) -> &'static str {
    match name {
        "list_agents" => "list_agents",
        "list_history" => "list_history",
        "list_sandboxes" => "list_sandboxes",
        "list_projects" => "list_projects",
        "overview" => "overview",
        "launch_options" => "launch_options",
        _ => "other",
    }
}

/// Logs the counts once `every` ([`every`]) has passed since the last
/// time, when any moved: `Load over 60.0 s: list order recomputed 12 (0.20/s), …`.
pub(crate) fn log_when_due(every: Duration) {
    if let Some(line) = due(Instant::now(), every) {
        eprintln!("{line}");
    }
}

fn due(now: Instant, every: Duration) -> Option<String> {
    let mut counts = COUNTS.lock().unwrap();
    let since = *counts.1.get_or_insert(now);
    let over = now.saturating_duration_since(since);
    if over < every {
        return None;
    }
    counts.1 = Some(now);
    let taken = std::mem::take(&mut counts.0);
    drop(counts);
    line(&taken, over)
}

/// The log line of `counts` over `over`, or none when nothing was counted.
fn line(counts: &BTreeMap<Count, u64>, over: Duration) -> Option<String> {
    if counts.is_empty() {
        return None;
    }
    let seconds = over.as_secs_f64().max(0.001);
    let parts: Vec<String> = counts
        .iter()
        .map(|(count, n)| format!("{} {n} ({:.2}/s)", count.label(), *n as f64 / seconds))
        .collect();
    Some(format!("Load over {:.1} s: {}", seconds, parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_log_as_rates_and_nothing_counted_logs_nothing() {
        assert_eq!(line(&BTreeMap::new(), Duration::from_secs(60)), None);
        let counts = BTreeMap::from([(Count::ListOrder, 30), (Count::Asked("list_history"), 6)]);
        assert_eq!(
            line(&counts, Duration::from_secs(60)).unwrap(),
            "Load over 60.0 s: list order recomputed 30 (0.50/s), asked the fleet list_history 6 (0.10/s)"
        );
    }
}
