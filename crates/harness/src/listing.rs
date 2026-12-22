//! Renews a list a harness caches (its model picker's) once it is stale, for
//! the ask that waits for that ([`crate::wire::ModelsRequest::renewed`]).

use anyhow::{Result, ensure};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const FRESH: Duration = Duration::from_secs(60 * 60);
/// How soon after a renewal that failed another may start, doubled each time
/// up to [`RETRY_MOST`].
const RETRY: Duration = Duration::from_secs(60);
const RETRY_MOST: Duration = Duration::from_secs(15 * 60);
/// The longest an ask waits for a renewal, past any renewal's own limit.
pub const RENEWAL: Duration = Duration::from_secs(40);

/// How old a list gets before it is renewed, as Claude Code's own does.
pub fn fresh() -> Duration {
    vendetta_protocol::timer("MODELS_FRESH", FRESH)
}

/// One list: whose it is (what equality says), when it is stale, and how it
/// is renewed.
pub trait Listing: Clone + PartialEq {
    /// When the list kept now is stale (ms since the epoch): 0 with none
    /// kept, `None` when nothing can renew it.
    fn stale_ms(&self) -> Option<i64>;
    /// Renews it where it is kept, bounded in time. The list kept before
    /// stays when it fails.
    fn renew(&self) -> Result<()>;
}

/// Renews lists one at a time, and remembers the last one that failed.
pub struct Keeper<L>(Mutex<Option<Failed<L>>>);

struct Failed<L> {
    listing: L,
    failures: u32,
    again: Instant,
}

impl<L: Listing> Keeper<L> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Renews `listing` when it is stale, unless that failed a moment ago,
    /// and returns once it is done.
    pub fn renew(&self, listing: &L) {
        let mut failed = self.0.lock().unwrap_or_else(|poison| poison.into_inner());
        let before = failed.as_ref().filter(|failed| failed.listing == *listing);
        if before.is_some_and(|failed| Instant::now() < failed.again) || !stale(listing) {
            return;
        }
        let failures = before.map_or(1, |failed| failed.failures + 1);
        let renewed = listing.renew().and_then(|()| {
            ensure!(!stale(listing), "It left the list as it was");
            Ok(())
        });
        *failed = renewed.err().map(|error| {
            eprintln!("Model list not renewed: {error:#}");
            Failed {
                listing: listing.clone(),
                failures,
                again: Instant::now() + backoff(failures),
            }
        });
    }
}

fn stale(listing: &impl Listing) -> bool {
    listing.stale_ms().is_some_and(|stale| stale <= now_ms())
}

fn backoff(failures: u32) -> Duration {
    vendetta_protocol::timer("MODELS_RETRY", RETRY)
        .saturating_mul(1 << (failures - 1).min(10))
        .min(RETRY_MOST)
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn millis(duration: Duration) -> i64 {
    duration.as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A list that renews when `online`, and counts its renewals.
    #[derive(Clone, PartialEq)]
    struct Counted<'a> {
        name: &'static str,
        online: &'a Cell<bool>,
        stale: &'a Cell<i64>,
        runs: &'a Cell<u32>,
    }

    impl Listing for Counted<'_> {
        fn stale_ms(&self) -> Option<i64> {
            Some(self.stale.get())
        }
        fn renew(&self) -> Result<()> {
            self.runs.set(self.runs.get() + 1);
            ensure!(self.online.get(), "offline");
            self.stale.set(now_ms() + millis(FRESH));
            Ok(())
        }
    }

    #[test]
    fn a_stale_list_is_renewed_and_one_that_failed_waits_longer_each_time() {
        assert_eq!([1, 2, 40].map(backoff), [RETRY, RETRY * 2, RETRY_MOST]);
        let (online, stale, runs) = (Cell::new(true), Cell::new(0), Cell::new(0));
        let list = |name| Counted {
            name,
            online: &online,
            stale: &stale,
            runs: &runs,
        };
        let keeper = Keeper::new();
        let runs_after = |name| {
            keeper.renew(&list(name));
            runs.get()
        };
        assert_eq!([runs_after("a"), runs_after("a")], [1, 1], "fresh");
        stale.set(0);
        online.set(false);
        assert_eq!([runs_after("a"), runs_after("a")], [2, 2], "just failed");
        // Another login's list has not failed.
        assert_eq!(runs_after("b"), 3);
        // Its wait over, it is tried again, and then waits twice as long.
        let over = || keeper.0.lock().unwrap().as_mut().unwrap().again = Instant::now();
        over();
        assert_eq!(runs_after("b"), 4);
        assert_eq!(keeper.0.lock().unwrap().as_ref().unwrap().failures, 2);
        online.set(true);
        over();
        assert_eq!(runs_after("b"), 5);
        assert!(keeper.0.lock().unwrap().is_none());
    }
}
