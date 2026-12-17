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
    /// A control request served: its method, and the plugin or program that asked.
    Served(&'static str, &'static str),
}

impl Count {
    fn label(&self) -> String {
        match self {
            Self::ListOrder => "list order recomputed".into(),
            Self::ListOrderRead(what) => format!("list order read {what}"),
            Self::Asked(method) => format!("asked the fleet {method}"),
            Self::Answered(method) => format!("answered the fleet {method}"),
            Self::Kept(method) => format!("reused the fleet {method}"),
            Self::Served(method, caller) => format!("served {method} to {caller}"),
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

/// The most distinct names [`name`] keeps; any past them counts as `other`.
const NAMES: usize = 512;

/// The longest name [`name`] keeps.
const NAME_BYTES: usize = 64;

/// Method `text` as the schema names it, or `other` for one no method has:
/// whatever a caller sends counts under a name it cannot choose.
pub(crate) fn served(text: &str) -> &'static str {
    static METHODS: std::sync::OnceLock<std::collections::HashSet<&'static str>> =
        std::sync::OnceLock::new();
    METHODS
        .get_or_init(|| vendetta_protocol::schema::methods().into_iter().collect())
        .get(text)
        .copied()
        .unwrap_or("other")
}

/// `text` as a name kept for the process's life, so a count never allocates
/// after its first: callers' plugins and programs are few.
pub(crate) fn name(text: &str) -> &'static str {
    if text.len() > NAME_BYTES {
        return "other";
    }
    vendetta_instance::instance_local! {
        static KEPT: Mutex<std::collections::HashSet<&'static str>> =
            Mutex::new(std::collections::HashSet::new());
    }
    let mut kept = KEPT.lock().unwrap();
    if let Some(name) = kept.get(text) {
        return name;
    }
    if kept.len() >= NAMES {
        return "other";
    }
    let name: &'static str = Box::leak(text.to_owned().into_boxed_str());
    kept.insert(name);
    name
}

/// How many of the busiest served methods a line names.
const SERVED: usize = 12;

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
    let part =
        |count: &Count, n: u64| format!("{} {n} ({:.2}/s)", count.label(), n as f64 / seconds);
    let (served, rest): (Vec<_>, Vec<_>) = counts
        .iter()
        .partition(|(count, _)| matches!(count, Count::Served(..)));
    let mut parts: Vec<String> = rest.into_iter().map(|(count, n)| part(count, *n)).collect();
    let mut served = served;
    served.sort_by(|left, right| right.1.cmp(left.1).then(left.0.cmp(right.0)));
    parts.extend(
        served
            .iter()
            .take(SERVED)
            .map(|(count, n)| part(count, **n)),
    );
    if served.len() > SERVED {
        let others: u64 = served[SERVED..].iter().map(|(_, n)| **n).sum();
        parts.push(format!(
            "served others {others} ({:.2}/s)",
            others as f64 / seconds
        ));
    }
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

    #[test]
    fn the_busiest_served_methods_come_last_by_count_and_the_rest_sum() {
        let mut counts = BTreeMap::from([(Count::ListOrder, 6)]);
        for i in 0..SERVED + 2 {
            counts.insert(
                Count::Served(name(&format!("m{i:02}")), "app"),
                i as u64 + 1,
            );
        }
        let line = line(&counts, Duration::from_secs(60)).unwrap();
        assert!(
            line.starts_with(
                "Load over 60.0 s: list order recomputed 6 (0.10/s), served m13 to app 14 (0.23/s), served m12 to app 13"
            ),
            "{line}"
        );
        assert!(line.ends_with("served others 3 (0.05/s)"), "{line}");
        assert!(std::ptr::eq(name("m01"), name("m01")));
    }

    /// A caller names its method, not what the load log keeps: a name no
    /// method has counts as `other`, however long.
    #[test]
    fn only_known_methods_are_named() {
        assert_eq!(served("list_history"), "list_history");
        assert_eq!(served("no_such_method"), "other");
        assert_eq!(served(&"x".repeat(1 << 20)), "other");
        assert_eq!(name(&"x".repeat(NAME_BYTES + 1)), "other");
    }
}
