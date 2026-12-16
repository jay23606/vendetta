//! An epoll set with an eventfd that wakes it: what the worker's one-thread
//! pollers (parked connections, the events writer, link channels, proxy
//! accepts) wait on.

use rustix::event::{EventfdFlags, Timespec, epoll, eventfd};
use std::{os::fd::OwnedFd, time::Duration};

pub use rustix::event::epoll::{Event, EventData, EventFlags};

/// The key [`Poller::wake`] reports under.
pub const WAKE: u64 = u64::MAX;

pub struct Poller {
    set: OwnedFd,
    wake: OwnedFd,
}

impl Poller {
    pub fn new() -> std::io::Result<Self> {
        let set = epoll::create(epoll::CreateFlags::CLOEXEC)?;
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        epoll::add(&set, &wake, EventData::new_u64(WAKE), EventFlags::IN)?;
        Ok(Self { set, wake })
    }

    pub fn add(
        &self,
        fd: impl std::os::fd::AsFd,
        key: u64,
        flags: EventFlags,
    ) -> std::io::Result<()> {
        Ok(epoll::add(&self.set, fd, EventData::new_u64(key), flags)?)
    }

    /// Arms `fd` again (after [`EventFlags::ONESHOT`]): it reports what is already ready.
    pub fn modify(
        &self,
        fd: impl std::os::fd::AsFd,
        key: u64,
        flags: EventFlags,
    ) -> std::io::Result<()> {
        Ok(epoll::modify(
            &self.set,
            fd,
            EventData::new_u64(key),
            flags,
        )?)
    }

    pub fn delete(&self, fd: impl std::os::fd::AsFd) {
        let _ = epoll::delete(&self.set, fd);
    }

    /// Waits up to `wait` (forever when none) and gives the ready keys with
    /// their flags; [`WAKE`] is read off and reported as its key.
    pub fn wait(&self, events: &mut Vec<Event>, wait: Option<Duration>) {
        events.clear();
        // Rounded up, so a deadline is never woken for just before it.
        let timeout = wait.map(|wait| {
            Timespec::try_from(wait + Duration::from_millis(1)).unwrap_or(Timespec {
                tv_sec: i32::MAX.into(),
                tv_nsec: 0,
            })
        });
        let _ = epoll::wait(
            &self.set,
            rustix::buffer::spare_capacity(events),
            timeout.as_ref(),
        );
        if events.iter().any(|event| event.data.u64() == WAKE) {
            let _ = rustix::io::read(&self.wake, &mut [0u8; 8]);
        }
    }

    /// Wakes [`Self::wait`].
    pub fn wake(&self) {
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }
}
