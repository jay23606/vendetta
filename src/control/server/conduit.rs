//! A connection's way out: its answers, written by the thread answering it,
//! and its events, queued and written by the server's one events writer,
//! which never waits on a slow reader.

use anyhow::Result;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    io::{ErrorKind, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};
use vendetta_protocol::{Event, Frame};

/// Events queued for one connection at most; past it, its reader gets one
/// `resync` in their place.
pub(super) const QUEUE: usize = 256;

/// How many events were queued for a connection, and how many its writer
/// has written or dropped.
#[derive(Default)]
pub(super) struct Written {
    pub(super) queued: AtomicU64,
    pub(super) done: Mutex<u64>,
    advanced: std::sync::Condvar,
}

impl Written {
    /// Waits, up to `limit`, until every event queued so far is written.
    pub(super) fn wait(&self, limit: Duration) {
        let queued = self.queued.load(Ordering::Acquire);
        let done = self.done.lock().unwrap();
        let _ = self
            .advanced
            .wait_timeout_while(done, limit, |done| *done < queued);
    }

    fn took(&self, events: u64) {
        if events == 0 {
            return;
        }
        *self.done.lock().unwrap() += events;
        self.advanced.notify_all();
    }
}

/// What goes out on one connection.
pub(super) struct Conduit {
    out: Mutex<Out>,
    /// The connection's stream, for watching whether its peer is still there.
    peer: UnixStream,
    /// `out`'s descriptor, which the events writer waits on for room.
    fd: RawFd,
    events: Mutex<Queue>,
    pub(super) written: Written,
    /// On the events writer's list to write.
    scheduled: AtomicBool,
    /// The events writer found an answer being written: its writer hands
    /// the events back once done.
    deferred: AtomicBool,
    closed: AtomicBool,
    outgoing: Arc<Outgoing>,
}

struct Out {
    stream: UnixStream,
    /// Events serialized but not yet all sent, from `sent` on.
    pending: Vec<u8>,
    sent: usize,
    /// How many events `pending` holds.
    holds: u64,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<Event>,
    overflowed: bool,
    seq: u64,
}

impl Conduit {
    pub(super) fn new(stream: &UnixStream, outgoing: &Arc<Outgoing>) -> std::io::Result<Arc<Self>> {
        let out = stream.try_clone()?;
        Ok(Arc::new(Self {
            fd: out.as_raw_fd(),
            out: Mutex::new(Out {
                stream: out,
                pending: Vec::new(),
                sent: 0,
                holds: 0,
            }),
            peer: stream.try_clone()?,
            events: Mutex::new(Queue::default()),
            written: Written::default(),
            scheduled: AtomicBool::new(false),
            deferred: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            outgoing: outgoing.clone(),
        }))
    }

    /// The connection's stream, to watch for its peer's end.
    pub(super) fn peer(&self) -> std::io::Result<UnixStream> {
        self.peer.try_clone()
    }

    /// Queues `event` for the events writer; a full queue drops it and
    /// sends `resync` once there is room. False once the connection ended.
    pub(super) fn queue(self: &Arc<Self>, event: &Event) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return false;
        }
        {
            let mut queue = self.events.lock().unwrap();
            if queue.overflowed {
                return true;
            }
            if queue.events.len() >= QUEUE {
                queue.overflowed = true;
            } else {
                queue.events.push_back(event.clone());
                self.written.queued.fetch_add(1, Ordering::AcqRel);
            }
        }
        self.outgoing.schedule(self);
        true
    }

    /// The connection ended: nothing more is written to it.
    pub(super) fn close(self: &Arc<Self>) {
        self.closed.store(true, Ordering::Release);
        self.outgoing.schedule(self);
    }

    /// Writes an answer, after the rest of any event begun: it waits on the
    /// reader, as only the thread answering this connection does.
    pub(super) fn answer(
        self: &Arc<Self>,
        write: impl FnOnce(&mut UnixStream) -> Result<()>,
    ) -> Result<()> {
        let result = {
            let mut out = self.out.lock().unwrap();
            let out = &mut *out;
            let begun = if out.sent < out.pending.len() {
                let written = out.stream.write_all(&out.pending[out.sent..]);
                out.pending.clear();
                out.sent = 0;
                self.written.took(std::mem::take(&mut out.holds));
                written.map_err(anyhow::Error::from)
            } else {
                Ok(())
            };
            begun.and_then(|()| write(&mut out.stream))
        };
        if self.deferred.swap(false, Ordering::AcqRel) {
            self.outgoing.schedule(self);
        }
        result
    }

    /// The events writer's turn: writes what it can without waiting.
    fn flush(&self) -> Flushed {
        if self.closed.load(Ordering::Acquire) {
            self.drop_queued();
            return Flushed::Ended;
        }
        let mut out = match self.out.try_lock() {
            Ok(out) => out,
            Err(TryLockError::WouldBlock) => {
                // An answer is being written: its writer hands the events back,
                // unless it finished before it could see this.
                self.deferred.store(true, Ordering::SeqCst);
                match self.out.try_lock() {
                    Ok(out) => out,
                    Err(TryLockError::WouldBlock) => return Flushed::Deferred,
                    Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                }
            }
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        };
        let out = &mut *out;
        loop {
            while out.sent < out.pending.len() {
                match send_now(out.stream.as_raw_fd(), &out.pending[out.sent..]) {
                    Ok(sent) => out.sent += sent,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        return Flushed::Blocked;
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => {
                        self.closed.store(true, Ordering::Release);
                        self.written.took(std::mem::take(&mut out.holds));
                        out.pending.clear();
                        out.sent = 0;
                        self.drop_queued();
                        return Flushed::Ended;
                    }
                }
            }
            self.written.took(std::mem::take(&mut out.holds));
            out.pending.clear();
            out.sent = 0;
            let mut queue = self.events.lock().unwrap();
            if queue.events.is_empty() && !queue.overflowed {
                return Flushed::Done;
            }
            let events: Vec<Event> = if queue.overflowed {
                queue.overflowed = false;
                out.holds = queue.events.len() as u64;
                queue.events.clear();
                vec![Event::Resync]
            } else {
                out.holds = queue.events.len() as u64;
                queue.events.drain(..).collect()
            };
            for event in events {
                queue.seq += 1;
                let frame = Frame::Event {
                    seq: queue.seq,
                    event,
                };
                if serde_json::to_writer(&mut out.pending, &frame).is_ok() {
                    out.pending.push(b'\n');
                }
            }
        }
    }

    fn drop_queued(&self) {
        let mut queue = self.events.lock().unwrap();
        self.written.took(queue.events.len() as u64);
        queue.events.clear();
        queue.overflowed = false;
    }
}

/// Sends what the socket takes now, never waiting.
fn send_now(fd: RawFd, bytes: &[u8]) -> std::io::Result<usize> {
    // SAFETY: a valid buffer of `bytes.len()` bytes and an open descriptor.
    let sent = unsafe {
        libc::send(
            fd,
            bytes.as_ptr().cast(),
            bytes.len(),
            libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
        )
    };
    if sent < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(sent as usize)
    }
}

enum Flushed {
    Done,
    /// Its reader is slow: written again once its socket takes more.
    Blocked,
    /// An answer is being written; its writer schedules it again.
    Deferred,
    Ended,
}

/// The events writer's list: connections with events to write.
pub(super) struct Outgoing {
    ready: Mutex<Vec<Arc<Conduit>>>,
    wake: OwnedFd,
    stop: AtomicBool,
}

impl Default for Outgoing {
    fn default() -> Self {
        // SAFETY: eventfd takes no pointers; its result is checked.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        assert!(fd >= 0, "an eventfd: {}", std::io::Error::last_os_error());
        Self {
            ready: Mutex::new(Vec::new()),
            // SAFETY: a descriptor just made, owned here alone.
            wake: unsafe { OwnedFd::from_raw_fd(fd) },
            stop: AtomicBool::new(false),
        }
    }
}

const WAKE: u64 = u64::MAX;

impl Outgoing {
    fn schedule(&self, conduit: &Arc<Conduit>) {
        if conduit.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        self.ready.lock().unwrap().push(conduit.clone());
        self.poke();
    }

    fn poke(&self) {
        let one = 1u64;
        // SAFETY: eight bytes from a live u64 to an open eventfd.
        unsafe { libc::write(self.wake.as_raw_fd(), (&raw const one).cast(), 8) };
    }

    /// Ends the writer started by [`Self::start`].
    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.poke();
    }

    /// Starts the one thread that writes every connection's events.
    pub(super) fn start(self: &Arc<Self>) -> std::io::Result<JoinHandle<()>> {
        // SAFETY: epoll_create1 takes no pointers; its result is checked.
        let epoll = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if epoll < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a descriptor just made, owned here alone.
        let epoll = unsafe { OwnedFd::from_raw_fd(epoll) };
        ctl(
            &epoll,
            libc::EPOLL_CTL_ADD,
            self.wake.as_raw_fd(),
            libc::EPOLLIN as u32,
            WAKE,
        )?;
        let outgoing = self.clone();
        vendetta_instance::Builder::new()
            .name("control-subscriber".into())
            .spawn(move || outgoing.run(&epoll))
    }

    fn run(&self, epoll: &OwnedFd) {
        // Connections whose readers are slow, by descriptor, until their
        // socket takes more.
        let mut blocked: HashMap<RawFd, Arc<Conduit>> = HashMap::new();
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; 64];
        let mut turn: Vec<Arc<Conduit>> = Vec::new();
        while !self.stop.load(Ordering::Acquire) {
            // SAFETY: a buffer of `events.len()` entries for the call's length.
            let ready = unsafe {
                libc::epoll_wait(
                    epoll.as_raw_fd(),
                    events.as_mut_ptr(),
                    events.len() as i32,
                    -1,
                )
            };
            for event in events.iter().take(ready.max(0) as usize) {
                if event.u64 == WAKE {
                    let mut count = 0u64;
                    // SAFETY: eight bytes into a live u64 from an open eventfd.
                    unsafe { libc::read(self.wake.as_raw_fd(), (&raw mut count).cast(), 8) };
                } else if let Some(conduit) = blocked.remove(&(event.u64 as RawFd)) {
                    let _ = ctl(epoll, libc::EPOLL_CTL_DEL, event.u64 as RawFd, 0, 0);
                    turn.push(conduit);
                }
            }
            turn.append(&mut self.ready.lock().unwrap());
            for conduit in turn.drain(..) {
                conduit.scheduled.store(false, Ordering::SeqCst);
                let fd = conduit.fd;
                if let Some(held) = blocked.get(&fd)
                    && Arc::ptr_eq(held, &conduit)
                {
                    // Already waiting for its socket; an end still ends it.
                    if conduit.closed.load(Ordering::Acquire) {
                        blocked.remove(&fd);
                        let _ = ctl(epoll, libc::EPOLL_CTL_DEL, fd, 0, 0);
                        conduit.drop_queued();
                    }
                    continue;
                }
                if let Flushed::Blocked = conduit.flush() {
                    let watched = (libc::EPOLLOUT | libc::EPOLLONESHOT) as u32;
                    if ctl(epoll, libc::EPOLL_CTL_ADD, fd, watched, fd as u64).is_ok() {
                        blocked.insert(fd, conduit);
                    }
                }
            }
        }
    }
}

fn ctl(epoll: &OwnedFd, op: i32, fd: RawFd, events: u32, data: u64) -> std::io::Result<()> {
    let mut event = libc::epoll_event { events, u64: data };
    // SAFETY: one valid epoll_event for the call's length.
    if unsafe { libc::epoll_ctl(epoll.as_raw_fd(), op, fd, &mut event) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// One answer, serialized into `buf` and written whole.
pub(super) fn respond(
    conduit: &Arc<Conduit>,
    buf: &mut Vec<u8>,
    id: u64,
    result: Result<Value>,
) -> Result<()> {
    conduit.answer(|stream| {
        vendetta_protocol::write_response(
            stream,
            buf,
            id,
            result,
            "Control response exceeds the frame limit",
        )
    })
}

/// One answer whose result is already JSON text.
pub(super) fn respond_raw(
    conduit: &Arc<Conduit>,
    buf: &mut Vec<u8>,
    id: u64,
    raw_result: &str,
) -> Result<()> {
    conduit.answer(|stream| {
        vendetta_protocol::write_raw_response(
            stream,
            buf,
            id,
            raw_result,
            "Control response exceeds the frame limit",
        )
    })
}
