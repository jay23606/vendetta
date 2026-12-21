//! Renews a list a harness caches (its model picker's) when it is asked for:
//! whoever asks takes the list as it is, and a stale one is renewed behind
//! the answer, one run at a time.

use anyhow::{Result, ensure};
use std::{
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const FRESH: Duration = Duration::from_secs(60 * 60);
/// How soon after a renewal that failed an ask starts another, doubled each
/// time up to [`RETRY_MOST`].
pub const RETRY: Duration = Duration::from_secs(60);
const RETRY_MOST: Duration = Duration::from_secs(15 * 60);
/// The longest [`Keeper::settled`] waits, past any renewal's own limit.
pub const SETTLED: Duration = Duration::from_secs(40);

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

/// Renews the list asked for, one at a time.
pub struct Keeper<L> {
    retry: Duration,
    state: Mutex<State<L>>,
    ended: Condvar,
}

struct State<L> {
    /// The list renewed last, whose failures these are.
    listing: Option<L>,
    running: bool,
    failures: u32,
    /// No renewal before this, after a failure.
    not_before: Option<Instant>,
}

impl<L: Listing> Keeper<L> {
    pub const fn new(retry: Duration) -> Self {
        Self {
            retry,
            state: Mutex::new(State {
                listing: None,
                running: false,
                failures: 0,
                not_before: None,
            }),
            ended: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State<L>> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `listing` is wanted: a stale one is renewed behind the caller, unless
    /// a renewal runs already or the last one failed a moment ago.
    pub fn asked(&'static self, listing: &L) {
        let mut state = self.state();
        if state.running {
            return;
        }
        if state.listing.as_ref() != Some(listing) {
            state.listing = Some(listing.clone());
            state.failures = 0;
            state.not_before = None;
        }
        if state.not_before.is_some_and(|at| Instant::now() < at)
            || listing.stale_ms().is_none_or(|stale| stale > now_ms())
        {
            return;
        }
        let listing = listing.clone();
        state.running = std::thread::Builder::new()
            .name("listing".into())
            .spawn(move || self.renew(&listing))
            .is_ok();
    }

    fn renew(&self, listing: &L) {
        let renewed = listing.renew().and_then(|()| {
            ensure!(
                listing.stale_ms().is_none_or(|stale| stale > now_ms()),
                "It left the list as it was"
            );
            Ok(())
        });
        let mut state = self.state();
        state.running = false;
        match renewed {
            Ok(()) => state.failures = 0,
            Err(error) => {
                eprintln!("Model list not renewed: {error:#}");
                state.failures += 1;
                state.not_before = Some(Instant::now() + self.backoff(state.failures));
            }
        }
        self.ended.notify_all();
    }

    /// [`Self::asked`], then waits until the renewal under way, if any, has
    /// ended: another list's first, then this one's.
    pub fn settled(&'static self, listing: &L) {
        let deadline = Instant::now() + SETTLED;
        for _ in 0..2 {
            self.asked(listing);
            let left = deadline.saturating_duration_since(Instant::now());
            drop(
                self.ended
                    .wait_timeout_while(self.state(), left, |state| state.running),
            );
        }
    }

    fn backoff(&self, failures: u32) -> Duration {
        vendetta_protocol::timer("MODELS_RETRY", self.retry)
            .saturating_mul(1 << failures.saturating_sub(1).min(10))
            .min(RETRY_MOST)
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
            ensure!(self.ends.lock().unwrap().recv()?, "offline");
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
            keeper.asked(&list);
        }
        assert_eq!(ran.recv_timeout(LONG), Ok("a"));
        keeper.asked(&list);
        end.send(true).unwrap();
        keeper.settled(&list);
        assert!(ran.try_recv().is_err(), "one renewal, however many asks");
        // Stale again: the very next ask renews it.
        list.stale.store(0, Ordering::SeqCst);
        end.send(true).unwrap();
        keeper.settled(&list);
        assert_eq!(ran.try_recv(), Ok("a"));
        assert!(list.stale_ms().unwrap() > now_ms());
    }

    #[test]
    fn settled_waits_out_another_lists_renewal_and_then_its_own() {
        let keeper = keeper(RETRY);
        let ((first, first_ran, first_end), (list, ran, end)) = (told("a"), told("b"));
        keeper.asked(&first);
        assert_eq!(first_ran.recv_timeout(LONG), Ok("a"));
        end.send(true).unwrap();
        let waiting = {
            let list = list.clone();
            std::thread::spawn(move || keeper.settled(&list))
        };
        first_end.send(true).unwrap();
        waiting.join().unwrap();
        assert_eq!(ran.try_recv(), Ok("b"));
        assert!(list.stale_ms().unwrap() > now_ms());
    }

    #[test]
    fn a_failure_waits_longer_each_time_and_another_list_does_not() {
        let slow = keeper(RETRY);
        assert_eq!(slow.backoff(1), RETRY);
        assert_eq!(slow.backoff(2), RETRY * 2);
        assert_eq!(slow.backoff(40), RETRY_MOST);
        let (list, ran, end) = told("a");
        end.send(false).unwrap();
        slow.settled(&list);
        assert_eq!(ran.try_recv(), Ok("a"));
        assert!(ran.try_recv().is_err(), "not again before its wait");
        // Another login's list has not failed.
        let (other, other_ran, other_end) = told("b");
        other_end.send(true).unwrap();
        slow.settled(&other);
        assert_eq!(other_ran.try_recv(), Ok("b"));
        // Its wait over, the next ask tries again.
        let quick = keeper(Duration::ZERO);
        let (list, ran, end) = told("a");
        for renewed in [false, false, true] {
            end.send(renewed).unwrap();
        }
        quick.settled(&list);
        quick.settled(&list);
        assert_eq!(ran.try_iter().count(), 3);
        assert!(list.stale_ms().unwrap() > now_ms());
    }
}
