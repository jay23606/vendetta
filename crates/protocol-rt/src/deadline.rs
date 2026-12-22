//! One deadline for everything a piece of work waits on: every call to another
//! process this thread makes meanwhile, over the control socket or a link, the
//! hello before it included, ends by then, however long it may take otherwise.
use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    static BY: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Does `work`, whose calls end by `deadline`, or by the earlier one of the
/// work this is part of.
pub fn by<T>(deadline: Instant, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<Instant>);
    impl Drop for Restore {
        fn drop(&mut self) {
            BY.set(self.0);
        }
    }
    let outer = BY.get();
    let _restore = Restore(outer);
    BY.set(Some(outer.map_or(deadline, |outer| outer.min(deadline))));
    work()
}

/// How long the work this is part of has left, when it has a deadline.
pub fn left() -> Option<Duration> {
    BY.get()
        .map(|by| by.saturating_duration_since(Instant::now()))
}

/// How long a call that may take `most` may wait: until the deadline of the
/// work it is part of, at the latest.
pub fn within(most: Duration) -> Duration {
    left().map_or(most, |left| most.min(left))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_waits_until_the_earliest_deadline_it_is_part_of() {
        let long = Duration::from_secs(60);
        let now = Instant::now();
        assert_eq!(within(long), long);
        by(now + Duration::from_secs(20), || {
            assert!(within(long) <= Duration::from_secs(20));
            assert_eq!(within(Duration::ZERO), Duration::ZERO);
            by(now + long, || {
                assert!(within(long) <= Duration::from_secs(20));
            });
            by(now, || assert_eq!(within(long), Duration::ZERO));
            assert!(within(long) > Duration::ZERO);
        });
        assert_eq!(within(long), long);
    }
}
