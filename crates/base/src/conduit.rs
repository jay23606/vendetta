//! A control connection's way out: its answers, written by the thread
//! answering it, and its events, queued and written by the server's one
//! events writer, which never waits on a slow reader. The worker's control
//! socket and the coordinator's write their connections here.

use anyhow::Result;
use rustix::net::{SendFlags, send};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    io::{ErrorKind, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering, fence},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use vendetta_protocol::poller::{Event as Interest, Events, PollMode, Poller};
use vendetta_protocol::{Event, Frame, bounded::Within};

/// Events queued for one connection at most; past it, its reader gets one
/// `resync` in their place.
pub const QUEUE: usize = 256;

/// How many events were queued for a connection, and how many its writer
/// has written or dropped.
#[derive(Default)]
pub struct Written {
    pub queued: AtomicU64,
    pub done: Mutex<u64>,
    advanced: std::sync::Condvar,
}

impl Written {
    /// Waits, up to `limit`, until every event queued so far is written.
    pub fn wait(&self, limit: Duration) {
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
pub struct Conduit {
    out: Mutex<Out>,
    /// The connection's stream, for watching whether its peer is still
    /// there, and which the events writer waits on for room.
    peer: UnixStream,
    events: Mutex<Queue>,
    pub written: Written,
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
    pub fn new(stream: &UnixStream, outgoing: &Arc<Outgoing>) -> std::io::Result<Arc<Self>> {
        let out = stream.try_clone()?;
        Ok(Arc::new(Self {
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
    pub fn peer(&self) -> std::io::Result<UnixStream> {
        self.peer.try_clone()
    }

    /// Queues `event` for the events writer; a full queue drops it and
    /// sends `resync` once there is room. False once the connection ended.
    pub fn queue(self: &Arc<Self>, event: &Event) -> bool {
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
    pub fn close(self: &Arc<Self>) {
        self.closed.store(true, Ordering::Release);
        self.outgoing.schedule(self);
    }

    /// Writes an answer, after the rest of any event begun, both by one
    /// deadline ([`reply_wait`]): it waits on the reader, as only the thread
    /// answering this connection does. Past it, or on any failure, the
    /// connection is shut: nothing more is written to it.
    pub fn answer(self: &Arc<Self>, write: impl FnOnce(&mut Within) -> Result<()>) -> Result<()> {
        let result = {
            let mut out = self.out.lock().unwrap();
            let out = &mut *out;
            let mut within = Within::new(&out.stream, Instant::now() + reply_wait());
            let begun = if out.sent < out.pending.len() {
                let written = within.write_all(&out.pending[out.sent..]);
                out.pending.clear();
                out.sent = 0;
                self.written.took(std::mem::take(&mut out.holds));
                written.map_err(anyhow::Error::from)
            } else {
                Ok(())
            };
            let result = begun.and_then(|()| write(&mut within)).map_err(unread);
            if result.is_err() {
                self.closed.store(true, Ordering::Release);
                let _ = out.stream.shutdown(std::net::Shutdown::Both);
            }
            result
        };
        // Unlocked before `deferred` is read, as [`Self::flush`] sets it
        // before it tries the lock again: one of the two sees the other.
        fence(Ordering::SeqCst);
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
                fence(Ordering::SeqCst);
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
                match send(&out.stream, &out.pending[out.sent..], SEND) {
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

enum Flushed {
    Done,
    /// Its reader is slow: written again once its socket takes more.
    Blocked,
    /// An answer is being written; its writer schedules it again.
    Deferred,
    Ended,
}

/// Sends that never wait; on Linux nor raise SIGPIPE (elsewhere Rust
/// ignores it).
#[cfg(target_os = "linux")]
const SEND: SendFlags = SendFlags::DONTWAIT.union(SendFlags::NOSIGNAL);
#[cfg(not(target_os = "linux"))]
const SEND: SendFlags = SendFlags::DONTWAIT;

/// The events writer's list: connections with events to write.
pub struct Outgoing {
    ready: Mutex<Vec<Arc<Conduit>>>,
    poller: Poller,
    stop: AtomicBool,
}

impl Default for Outgoing {
    fn default() -> Self {
        Self {
            ready: Mutex::new(Vec::new()),
            poller: Poller::new().expect("the events writer's poller"),
            stop: AtomicBool::new(false),
        }
    }
}

impl Outgoing {
    fn schedule(&self, conduit: &Arc<Conduit>) {
        if conduit.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        self.ready.lock().unwrap().push(conduit.clone());
        self.poke();
    }

    fn poke(&self) {
        self.poller.wake();
    }

    /// Ends the writer started by [`Self::start`].
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.poke();
    }

    /// Starts the one thread, named `name`, that writes every connection's events.
    pub fn start(self: &Arc<Self>, name: &str) -> std::io::Result<JoinHandle<()>> {
        let outgoing = self.clone();
        vendetta_instance::Builder::new()
            .name(name.into())
            .spawn(move || outgoing.run())
    }

    fn run(&self) {
        // Connections whose readers are slow, by descriptor, until their
        // socket takes more.
        let mut blocked: HashMap<RawFd, Arc<Conduit>> = HashMap::new();
        let mut events = Events::new();
        let mut turn: Vec<Arc<Conduit>> = Vec::new();
        while !self.stop.load(Ordering::Acquire) {
            self.poller.wait(&mut events, None);
            for event in events.iter() {
                if let Some(conduit) = blocked.remove(&(event.key as RawFd)) {
                    self.poller.delete(&conduit.peer);
                    turn.push(conduit);
                }
            }
            turn.append(&mut self.ready.lock().unwrap());
            for conduit in turn.drain(..) {
                conduit.scheduled.store(false, Ordering::SeqCst);
                let fd = conduit.peer.as_raw_fd();
                if let Some(held) = blocked.get(&fd)
                    && Arc::ptr_eq(held, &conduit)
                {
                    // Already waiting for its socket; an end still ends it.
                    if conduit.closed.load(Ordering::Acquire) {
                        blocked.remove(&fd);
                        self.poller.delete(&conduit.peer);
                        conduit.drop_queued();
                    }
                    continue;
                }
                if let Flushed::Blocked = conduit.flush() {
                    let room = Interest::writable(fd as usize);
                    if self
                        .poller
                        .add(&conduit.peer, room, PollMode::Oneshot)
                        .is_ok()
                    {
                        blocked.insert(fd, conduit);
                    }
                }
            }
        }
        for conduit in blocked.values() {
            self.poller.delete(&conduit.peer);
        }
    }
}

/// How long an answer may wait on a client that does not read it before the
/// connection ends: a client that stopped reading would otherwise hold its
/// connection's thread, and every answer after, for good.
fn reply_wait() -> Duration {
    vendetta_protocol::deadline("CONTROL_REPLY", Duration::from_secs(30))
}

/// An answer that timed out says so; other errors stay as they are.
fn unread(error: anyhow::Error) -> anyhow::Error {
    let timed_out = error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == ErrorKind::TimedOut);
    if timed_out {
        error.context(format!(
            "The client read no reply in {} s",
            reply_wait().as_secs_f32()
        ))
    } else {
        error
    }
}

/// The most a connection's reply buffer keeps between its answers: one
/// answer as long as a whole history listing's (~250 KB) would otherwise stay
/// with each connection that ever read one.
const REPLY_KEPT: usize = 16 * 1024;

/// Lets go of a buffer a long answer grew.
fn keep_small(buf: &mut Vec<u8>) {
    if buf.capacity() > REPLY_KEPT {
        *buf = Vec::with_capacity(4096);
    }
}

/// One answer, serialized into `buf` and written whole.
pub fn respond(
    conduit: &Arc<Conduit>,
    buf: &mut Vec<u8>,
    id: u64,
    result: Result<Value>,
) -> Result<()> {
    let written = conduit.answer(|stream| {
        vendetta_protocol::write_response(
            stream,
            buf,
            id,
            result,
            "Control response exceeds the frame limit",
        )
    });
    keep_small(buf);
    written
}

/// One answer whose result is already JSON text.
pub fn respond_raw(
    conduit: &Arc<Conduit>,
    buf: &mut Vec<u8>,
    id: u64,
    raw_result: &str,
) -> Result<()> {
    let written = conduit.answer(|stream| {
        vendetta_protocol::write_raw_response(
            stream,
            buf,
            id,
            raw_result,
            "Control response exceeds the frame limit",
        )
    });
    keep_small(buf);
    written
}
