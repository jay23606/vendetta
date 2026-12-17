//! The `polling` crate's poller (epoll, kqueue) with its one unsafe call
//! kept here: what the worker's one-thread pollers (parked connections, the
//! events writer, link channels and pipes, proxy accepts) wait on.

use std::{
    os::fd::{AsFd, AsRawFd},
    time::Duration,
};

pub use polling::{Event, Events, PollMode};

pub struct Poller(polling::Poller);

impl Poller {
    pub fn new() -> std::io::Result<Self> {
        polling::Poller::new().map(Self)
    }

    /// Watches `source` for `interest`. Every caller deletes a source before
    /// it closes it.
    pub fn add(&self, source: &impl AsFd, interest: Event, mode: PollMode) -> std::io::Result<()> {
        // SAFETY: `source` is deleted before it is closed, by the contract above.
        unsafe {
            self.0
                .add_with_mode(source.as_fd().as_raw_fd(), interest, mode)
        }
    }

    /// Arms `source` again (after [`PollMode::Oneshot`]): it reports what is already ready.
    pub fn modify(
        &self,
        source: &impl AsFd,
        interest: Event,
        mode: PollMode,
    ) -> std::io::Result<()> {
        self.0.modify_with_mode(source.as_fd(), interest, mode)
    }

    pub fn delete(&self, source: &impl AsFd) {
        let _ = self.0.delete(source.as_fd());
    }

    /// Waits up to `wait` (forever when none), or until [`Self::wake`].
    pub fn wait(&self, events: &mut Events, wait: Option<Duration>) {
        events.clear();
        let _ = self.0.wait(events, wait);
    }

    /// Wakes [`Self::wait`].
    pub fn wake(&self) {
        let _ = self.0.notify();
    }
}

/// Readable while any source it watches is ready: a poller one other
/// poller watches, as the coordinator's links are parked.
impl AsFd for Poller {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}
