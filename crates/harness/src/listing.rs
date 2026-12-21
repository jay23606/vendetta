//! Keeps a list a harness caches (its model picker's) current behind the
//! answers: whoever asks takes the list as it is, and one thread renews it
//! once it is stale, for as long as someone asked within [`ASKED_WITHIN`], so
//! a client that reads it once, when it connects, still finds a current one.

use anyhow::Result;
use std::{
    sync::{Condvar, Mutex, MutexGuard},
    time::Duration,
};

const FRESH: Duration = Duration::from_secs(60 * 60);
/// How long after the last ask a list is still renewed.
pub const ASKED_WITHIN: Duration = Duration::from_secs(24 * 60 * 60);
/// How soon a renewal that failed runs again, doubled each time up to
/// [`RETRY_MOST`].
pub const RETRY: Duration = Duration::from_secs(60);
pub const RETRY_MOST: Duration = Duration::from_secs(15 * 60);

/// How old a list gets before it is renewed, as Claude Code's own does.
pub fn fresh() -> Duration {
    vendetta_protocol::timer("MODELS_FRESH", FRESH)
}

/// One list: whose it is (what equality says), when it is stale, and how it
/// is renewed.
pub trait Listing: Clone + PartialEq + Send + 'static {
    /// When the list kept now is stale (ms since the epoch): 0 with none
    /// kept, `None` when nothing can renew it.
    fn stale_ms(&self) -> Option<i64>;
    /// Renews it where it is kept, bounded in time. The list kept before
    /// stays when it fails.
    fn renew(&self) -> Result<()>;
}

/// Renews the list asked for last, on one thread.
pub struct Keeper<L> {
    retry: Duration,
    state: Mutex<State<L>>,
    changed: Condvar,
}

struct State<L> {
    asked: Option<(L, i64)>,
    running: bool,
    failures: u32,
    /// No renewal before this, after a failure (ms).
    not_before: i64,
    /// Renewals ended, well or not.
    renewals: u64,
}

impl<L: Listing> Default for Keeper<L> {
    fn default() -> Self {
        Self::new(RETRY)
    }
}

impl<L: Listing> Keeper<L> {
    pub const fn new(retry: Duration) -> Self {
        Self {
            retry,
            state: Mutex::new(State {
                asked: None,
                running: false,
                failures: 0,
                not_before: 0,
                renewals: 0,
            }),
            changed: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State<L>> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `listing` is wanted: it is renewed when stale. Never waits.
    pub fn asked(&'static self, listing: L) {
        let mut state = self.state();
        if state
            .asked
            .as_ref()
            .is_none_or(|(kept, _)| *kept != listing)
        {
            state.failures = 0;
            state.not_before = 0;
        }
        state.asked = Some((listing, now_ms()));
        if !state.running {
            state.running = std::thread::Builder::new()
                .name("listing".into())
                .spawn(move || self.keep())
                .is_ok();
        }
        // The wait below counts no time asleep: a laptop waking looks again.
        self.changed.notify_all();
    }

    fn keep(&self) {
        let mut state = self.state();
        while let Some((listing, asked)) = state.asked.clone() {
            let not_before = state.not_before;
            drop(state);
            let now = now_ms();
            let due = listing.stale_ms().map(|stale| stale.max(not_before));
            let renewed = (due.is_some_and(|due| due <= now)
                && now < asked.saturating_add(millis(ASKED_WITHIN)))
            .then(|| {
                listing.renew().and_then(|()| {
                    anyhow::ensure!(
                        listing.stale_ms().is_none_or(|stale| stale > now_ms()),
                        "It left the list as it was"
                    );
                    Ok(())
                })
            });
            state = self.state();
            if let Some(renewed) = renewed {
                if let Err(error) = &renewed {
                    eprintln!("Model list not renewed: {error:#}");
                }
                state.renewals += 1;
                if state
                    .asked
                    .as_ref()
                    .is_some_and(|(kept, _)| *kept == listing)
                {
                    state.failures = if renewed.is_ok() {
                        0
                    } else {
                        state.failures + 1
                    };
                    state.not_before = if renewed.is_ok() {
                        0
                    } else {
                        now_ms() + millis(self.backoff(state.failures))
                    };
                }
                self.changed.notify_all();
                continue;
            }
            // Asked again, or for another list, while its time was read.
            if state
                .asked
                .as_ref()
                .is_none_or(|(kept, at)| *kept != listing || *at != asked)
            {
                continue;
            }
            let ends = asked.saturating_add(millis(ASKED_WITHIN));
            if due.is_none() || now >= ends {
                break;
            }
            let wait = due.unwrap_or(ends).min(ends) - now;
            state = self
                .changed
                .wait_timeout(state, Duration::from_millis(wait.max(1) as u64))
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
        state.asked = None;
        state.running = false;
        self.changed.notify_all();
    }

    fn backoff(&self, failures: u32) -> Duration {
        vendetta_protocol::timer("MODELS_RETRY", self.retry)
            .saturating_mul(1 << failures.saturating_sub(1).min(10))
            .min(RETRY_MOST)
    }

    /// Waits until `renewals` renewals have ended, for tests.
    pub fn wait_renewals(&self, renewals: u64, limit: Duration) -> bool {
        !self
            .changed
            .wait_timeout_while(self.state(), limit, |state| state.renewals < renewals)
            .unwrap_or_else(|poison| poison.into_inner())
            .1
            .timed_out()
    }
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
    use std::sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
        mpsc,
    };

    const LONG: Duration = Duration::from_secs(20);

    /// A list whose renewal says it runs and waits to be told how it ends.
    #[derive(Clone)]
    struct Told {
        name: &'static str,
        stale: Arc<AtomicI64>,
        runs: mpsc::Sender<&'static str>,
        ends: Arc<Mutex<mpsc::Receiver<bool>>>,
    }

    impl PartialEq for Told {
        fn eq(&self, other: &Self) -> bool {
            self.name == other.name
        }
    }

    impl Listing for Told {
        fn stale_ms(&self) -> Option<i64> {
            Some(self.stale.load(Ordering::SeqCst))
        }
        fn renew(&self) -> Result<()> {
            self.runs.send(self.name)?;
            anyhow::ensure!(self.ends.lock().unwrap().recv()?, "offline");
            self.stale.store(now_ms() + millis(FRESH), Ordering::SeqCst);
            Ok(())
        }
    }

    fn told(name: &'static str) -> (Told, mpsc::Receiver<&'static str>, mpsc::Sender<bool>) {
        let (runs, ran) = mpsc::channel();
        let (end, ends) = mpsc::channel();
        let told = Told {
            name,
            stale: Arc::default(),
            runs,
            ends: Arc::new(Mutex::new(ends)),
        };
        (told, ran, end)
    }

    fn keeper(retry: Duration) -> &'static Keeper<Told> {
        Box::leak(Box::new(Keeper::new(retry)))
    }

    #[test]
    fn asking_never_waits_and_a_stale_list_is_renewed_once() {
        let keeper = keeper(RETRY);
        let (list, ran, end) = told("a");
        // The renewal is held: every ask still returns.
        for _ in 0..3 {
            keeper.asked(list.clone());
        }
        assert_eq!(ran.recv_timeout(LONG), Ok("a"));
        keeper.asked(list.clone());
        assert!(ran.try_recv().is_err(), "one renewal at a time");
        end.send(true).unwrap();
        assert!(keeper.wait_renewals(1, LONG));
        keeper.asked(list.clone());
        // Stale again: renewed with no one but the last ask to thank.
        list.stale.store(0, Ordering::SeqCst);
        keeper.asked(list);
        assert_eq!(ran.recv_timeout(LONG), Ok("a"));
        end.send(true).unwrap();
        assert!(keeper.wait_renewals(2, LONG));
    }

    #[test]
    fn a_list_going_stale_is_renewed_without_another_ask() {
        let keeper = keeper(RETRY);
        let (list, ran, end) = told("a");
        list.stale.store(now_ms() + 50, Ordering::SeqCst);
        keeper.asked(list);
        assert_eq!(ran.recv_timeout(LONG), Ok("a"));
        end.send(true).unwrap();
        assert!(keeper.wait_renewals(1, LONG));
    }

    #[test]
    fn a_failure_waits_longer_each_time_and_another_list_does_not() {
        let slow = keeper(RETRY);
        assert_eq!(slow.backoff(1), RETRY);
        assert_eq!(slow.backoff(2), RETRY * 2);
        assert_eq!(slow.backoff(40), RETRY_MOST);
        let (list, ran, end) = told("a");
        slow.asked(list.clone());
        assert_eq!(ran.recv_timeout(LONG), Ok("a"));
        end.send(false).unwrap();
        assert!(slow.wait_renewals(1, LONG));
        slow.asked(list);
        {
            let state = slow.state();
            assert_eq!(state.failures, 1);
            assert!(state.not_before > now_ms(), "not again before its wait");
        }
        // Another login's list has not failed.
        let (other, other_ran, other_end) = told("b");
        slow.asked(other);
        assert_eq!(other_ran.recv_timeout(LONG), Ok("b"));
        assert!(ran.try_recv().is_err());
        other_end.send(true).unwrap();
        assert!(slow.wait_renewals(2, LONG));
        // One that failed is tried again by itself.
        let quick = keeper(Duration::from_millis(1));
        let (list, ran, end) = told("a");
        quick.asked(list);
        for renewed in [false, false, true] {
            assert_eq!(ran.recv_timeout(LONG), Ok("a"));
            end.send(renewed).unwrap();
        }
        assert!(quick.wait_renewals(3, LONG));
    }
}
