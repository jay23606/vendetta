//! Byte streams carried over a link: each pipe joins a local socket on one
//! end to one on the other. Either end opens a pipe, numbered in its own
//! range ([`Side`]); the other accepts it. Both ends run the same code: one
//! thread per [`Pipes`] (`link pipes`) waits on every pipe's socket in one
//! poller, reads it into `data` lines while the peer has room, writes the
//! peer's `data` to it and acks what it wrote, and joins accepted pipes to
//! their sockets ([`Pipes::join`]). Each direction holds at most [`WINDOW`]
//! bytes not yet acked, so neither side buffers more, whatever the far
//! socket's reader does. `eof` is a half-close, `shut` an end of both ways.

use crate::Side;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::io::{ErrorKind, Read, Write};
use std::{
    collections::{HashMap, VecDeque},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use vendetta_protocol_rt::poller::{Event, PollMode, Poller};

/// Bytes either direction of a pipe may have in flight, not yet acked.
pub const WINDOW: usize = 256 * 1024;
/// The most one `data` line carries.
pub const CHUNK: usize = 32 * 1024;
/// Pipes open at once on one link, unless it says otherwise ([`Pipes::with_most`]).
pub const MAX_PIPES: usize = 64;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Pipe {
    /// Bytes, base64.
    Data { s: u32, data: String },
    /// The receiver wrote `n` more bytes to its socket: the sender may send them again.
    Ack { s: u32, n: u64 },
    /// The sender's socket will send nothing more; the receiver shuts its write side.
    Eof { s: u32 },
    /// The pipe is gone both ways.
    Shut {
        s: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

/// Writes a line to the peer; false once the link is down.
pub type Sender = Box<dyn Fn(Pipe) -> bool + Send + Sync>;

pub struct Pipes {
    side: Side,
    pub(super) send: Sender,
    pub(super) streams: Mutex<HashMap<u32, Arc<Stream>>>,
    /// The next number this end tries for a pipe it opens, within its range.
    next: Mutex<u32>,
    /// Pipes open at once, either end's.
    most: usize,
    /// Keys for the poller, one per pipe.
    keys: AtomicUsize,
    pub(super) poll: Poll,
    /// How long the pipes' thread waits for another pipe once the last one
    /// ended: a burst of requests keeps one warm thread, whose stack, buffers
    /// and allocator arena a new one would start cold.
    pub(super) linger: Duration,
}

/// A resumable pipe suspended across a link restart, with its local socket
/// and committed byte positions.
pub struct SuspendedPipe {
    pub id: String,
    pub target: String,
    pub socket_name: String,
    pub socket: UnixStream,
    pub tx_offset: u64,
    pub tx_acked: u64,
    pub rx_written: u64,
    pub sent_eof: bool,
    pub wrote_eof: bool,
    /// Unacked bytes in `[tx_acked, tx_offset)`.
    pub unacked: Vec<u8>,
}

/// Serializable metadata of a [`SuspendedPipe`] for FD-passing handover.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SuspendedPipeMeta {
    pub id: String,
    pub target: String,
    pub socket_name: String,
    pub tx_offset: u64,
    pub tx_acked: u64,
    pub rx_written: u64,
    pub sent_eof: bool,
    pub wrote_eof: bool,
    pub unacked: String,
}

impl SuspendedPipe {
    pub fn into_parts(self) -> (SuspendedPipeMeta, UnixStream) {
        (
            SuspendedPipeMeta {
                id: self.id,
                target: self.target,
                socket_name: self.socket_name,
                tx_offset: self.tx_offset,
                tx_acked: self.tx_acked,
                rx_written: self.rx_written,
                sent_eof: self.sent_eof,
                wrote_eof: self.wrote_eof,
                unacked: STANDARD.encode(&self.unacked),
            },
            self.socket,
        )
    }

    pub fn from_parts(meta: SuspendedPipeMeta, socket: UnixStream) -> anyhow::Result<Self> {
        let unacked = STANDARD.decode(meta.unacked.as_bytes())?;
        anyhow::ensure!(
            meta.tx_offset.saturating_sub(meta.tx_acked) == unacked.len() as u64
                && unacked.len() <= WINDOW,
            "Invalid suspended pipe unacked window"
        );
        Ok(Self {
            id: meta.id,
            target: meta.target,
            socket_name: meta.socket_name,
            socket,
            tx_offset: meta.tx_offset,
            tx_acked: meta.tx_acked,
            rx_written: meta.rx_written,
            sent_eof: meta.sent_eof,
            wrote_eof: meta.wrote_eof,
            unacked,
        })
    }
}

pub(super) struct ResumeInfo {
    pub(super) id: String,
    pub(super) target: String,
    pub(super) socket_name: String,
}

pub(super) struct Stream {
    pub(super) s: u32,
    /// The poller's key for its socket, never used again by these pipes.
    pub(super) key: usize,
    pub(super) resume: Option<ResumeInfo>,
    pub(super) socket: OnceLock<UnixStream>,
    pub(super) state: Mutex<State>,
}

#[derive(Default)]
pub(super) struct State {
    /// Sent to the peer, not acked yet.
    pub(super) in_flight: usize,
    pub(super) tx_offset: u64,
    pub(super) tx_acked: u64,
    pub(super) unacked: VecDeque<u8>,
    pub(super) rx_written: u64,
    /// The peer's bytes, not written to the socket yet; the first from `written`.
    pub(super) inbound: VecDeque<Vec<u8>>,
    pub(super) written: usize,
    pub(super) inbound_bytes: usize,
    pub(super) got_eof: bool,
    pub(super) sent_eof: bool,
    pub(super) wrote_eof: bool,
    pub(super) shut: bool,
    pub(super) suspended: bool,
    pub(super) pending_resume: bool,
    /// The pipes' thread copies its socket: only it, only under this lock,
    /// so a pipe no longer driven is touched by no one.
    pub(super) driving: bool,
    /// Its socket's readiness, as the poller last told and the copying since found.
    pub(super) readable: bool,
    pub(super) writable: bool,
    /// Waiting in the thread's list to be copied.
    pub(super) marked: bool,
}

/// The pipes' one thread: their sockets, the joins it makes, and the pipes to copy again.
pub(super) struct Poll {
    pub(super) poller: Poller,
    pub(super) state: Mutex<Polled>,
    /// Pipes the peer's lines gave something to do: bytes to write, room to read.
    pub(super) dirty: Mutex<Vec<Arc<Stream>>>,
}

#[derive(Default)]
pub(super) struct Polled {
    pub(super) driven: HashMap<usize, Arc<Stream>>,
    pub(super) joining: HashMap<usize, Join>,
    /// The thread runs.
    pub(super) running: bool,
    /// The link ended: the thread ends with its last pipe, without lingering.
    pub(super) ended: bool,
}

/// A pipe joining its local socket: connecting, then writing its header.
pub(super) struct Join {
    pub(super) s: u32,
    pub(super) path: PathBuf,
    pub(super) header: Vec<u8>,
    pub(super) written: usize,
    pub(super) socket: Option<UnixStream>,
    pub(super) deadline: Instant,
    /// When to try again; waiting on the socket, its deadline.
    pub(super) again: Instant,
    pub(super) registered: bool,
}

/// What one turn of copying sends the peer, once the pipe's lock is let go.
pub(super) enum Out {
    Data(String),
    Ack(u64),
    Eof,
}

mod io;
#[cfg(test)]
mod tests;

impl Pipes {
    pub fn new(side: Side, send: Sender) -> Arc<Self> {
        Self::with_most(side, send, MAX_PIPES)
    }

    /// Pipes taking at most `most` open at once; both ends of a link take the same.
    pub fn with_most(side: Side, send: Sender, most: usize) -> Arc<Self> {
        Self::lingering(side, send, most, linger())
    }

    pub(super) fn lingering(side: Side, send: Sender, most: usize, linger: Duration) -> Arc<Self> {
        Arc::new(Self {
            side,
            send,
            streams: Mutex::default(),
            next: Mutex::new(0),
            most,
            keys: AtomicUsize::new(0),
            poll: Poll {
                poller: Poller::new().expect("a pipes poller"),
                state: Mutex::default(),
                dirty: Mutex::default(),
            },
            linger,
        })
    }

    /// Pipes open now, either end's.
    pub fn len(&self) -> usize {
        self.streams.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Opens a pipe of this end's, before its socket is connected: its
    /// number, for the line that tells the peer, which then accepts it.
    pub fn open(&self) -> anyhow::Result<u32> {
        self.open_with_resume(None)
    }

    /// Opens a resumable pipe of this end's, tagged with `id` and its target/socket.
    pub fn open_resumable(
        &self,
        id: String,
        target: String,
        socket_name: String,
    ) -> anyhow::Result<u32> {
        self.open_with_resume(Some(ResumeInfo {
            id,
            target,
            socket_name,
        }))
    }

    fn open_with_resume(&self, resume: Option<ResumeInfo>) -> anyhow::Result<u32> {
        let mut streams = self.streams.lock().unwrap();
        anyhow::ensure!(streams.len() < self.most, "Too many connections");
        let s = self.free_number(&streams);
        streams.insert(s, self.stream(s, resume, None, State::default()));
        Ok(s)
    }

    /// The next number of this end's not open: fewer than `most` are, so one is near.
    fn free_number(&self, streams: &HashMap<u32, Arc<Stream>>) -> u32 {
        let mut next = self.next.lock().unwrap();
        loop {
            let s = self.side.number(*next);
            *next = (*next + 1) % Side::RANGE;
            if !streams.contains_key(&s) {
                return s;
            }
        }
    }

    fn stream(
        &self,
        s: u32,
        resume: Option<ResumeInfo>,
        socket: Option<UnixStream>,
        state: State,
    ) -> Arc<Stream> {
        Arc::new(Stream {
            s,
            key: self.keys.fetch_add(1, Ordering::Relaxed),
            resume,
            socket: socket.map(OnceLock::from).unwrap_or_default(),
            state: Mutex::new(state),
        })
    }

    /// Takes the peer's pipe `s`, before its socket is connected: the peer's
    /// bytes wait for [`Pipes::start`].
    pub fn accept(&self, s: u32) -> anyhow::Result<()> {
        self.accept_with_resume(s, None)
    }

    /// Takes the peer's resumable pipe `s`, tagged with `id`.
    pub fn accept_resumable(
        &self,
        s: u32,
        id: String,
        target: String,
        socket_name: String,
    ) -> anyhow::Result<()> {
        self.accept_with_resume(
            s,
            Some(ResumeInfo {
                id,
                target,
                socket_name,
            }),
        )
    }

    fn accept_with_resume(&self, s: u32, resume: Option<ResumeInfo>) -> anyhow::Result<()> {
        anyhow::ensure!(!self.side.owns(s), "Pipe {s} is not the peer's to open");
        let mut streams = self.streams.lock().unwrap();
        anyhow::ensure!(!streams.contains_key(&s), "Pipe {s} is open already");
        anyhow::ensure!(streams.len() < self.most, "Too many connections");
        streams.insert(s, self.stream(s, resume, None, State::default()));
        Ok(())
    }

    /// A suspended pipe's state, taken up again.
    fn resumed(suspended: &mut SuspendedPipe, pending_resume: bool) -> State {
        State {
            in_flight: suspended.unacked.len(),
            tx_offset: suspended.tx_offset,
            tx_acked: suspended.tx_acked,
            unacked: VecDeque::from(std::mem::take(&mut suspended.unacked)),
            rx_written: suspended.rx_written,
            got_eof: suspended.wrote_eof,
            sent_eof: suspended.sent_eof,
            wrote_eof: suspended.wrote_eof,
            pending_resume,
            ..State::default()
        }
    }

    /// Registers a previously suspended opener pipe waiting for the peer's resume ack.
    pub fn open_resuming(&self, mut suspended: SuspendedPipe) -> anyhow::Result<u32> {
        let mut streams = self.streams.lock().unwrap();
        anyhow::ensure!(streams.len() < self.most, "Too many connections");
        let s = self.free_number(&streams);
        let _ = suspended.socket.set_nonblocking(true);
        let state = Self::resumed(&mut suspended, true);
        let resume = ResumeInfo {
            id: suspended.id,
            target: suspended.target,
            socket_name: suspended.socket_name,
        };
        streams.insert(
            s,
            self.stream(s, Some(resume), Some(suspended.socket), state),
        );
        Ok(s)
    }

    /// Completes resuming an opener pipe once the peer reports `(peer_rx, peer_weof)`.
    pub fn finish_resume_open(self: &Arc<Self>, s: u32, peer_rx: u64, peer_weof: bool) {
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            return;
        };
        let (replay, send_eof) = {
            let mut state = stream.state.lock().unwrap();
            if !state.pending_resume
                || state.shut
                || state.suspended
                || peer_rx < state.tx_acked
                || peer_rx > state.tx_offset
            {
                drop(state);
                self.shut(s, Some("Invalid pipe resume state".into()), true);
                return;
            }
            let ack = (peer_rx - state.tx_acked) as usize;
            state.tx_acked = peer_rx;
            state.unacked.drain(..ack);
            state.in_flight = state.unacked.len();
            state.pending_resume = false;
            let replay: Vec<u8> = state.unacked.iter().copied().collect();
            (replay, state.sent_eof && !peer_weof)
        };
        if self.send_replay(s, &replay, send_eof, stream.resume.is_some()) {
            self.drive(&stream);
        }
    }

    /// If opener pipe `s` is still awaiting resume and has never received any
    /// bytes or peer acks, returns its `(id, target, socket_name)` so the
    /// caller can re-open it as a fresh `Connect` and call [`Self::finish_resume_open`].
    pub fn reopen_pending_resume(&self, s: u32) -> Option<(String, String, String)> {
        let stream = self.streams.lock().unwrap().get(&s).cloned()?;
        let info = stream.resume.as_ref()?;
        let state = stream.state.lock().unwrap();
        if state.pending_resume
            && !state.shut
            && !state.suspended
            && state.tx_acked == 0
            && state.rx_written == 0
            && !state.wrote_eof
        {
            Some((
                info.id.clone(),
                info.target.clone(),
                info.socket_name.clone(),
            ))
        } else {
            None
        }
    }

    /// Registers a previously suspended acceptor pipe on `s` and returns our
    /// `(rx_written, wrote_eof)`. Call [`Self::start_resumed_accept`] after
    /// sending `ResumedPipe`.
    pub fn resume_accept(
        self: &Arc<Self>,
        s: u32,
        mut suspended: SuspendedPipe,
        peer_rx: u64,
        _peer_weof: bool,
    ) -> anyhow::Result<(u64, bool)> {
        anyhow::ensure!(!self.side.owns(s), "Pipe {s} is not the peer's to resume");
        anyhow::ensure!(
            peer_rx >= suspended.tx_acked && peer_rx <= suspended.tx_offset,
            "Invalid peer rx offset on pipe {s}"
        );
        let mut streams = self.streams.lock().unwrap();
        anyhow::ensure!(!streams.contains_key(&s), "Pipe {s} is open already");
        anyhow::ensure!(streams.len() < self.most, "Too many connections");
        let ack = (peer_rx - suspended.tx_acked) as usize;
        suspended.unacked.drain(..ack);
        suspended.tx_acked = peer_rx;
        let _ = suspended.socket.set_nonblocking(true);
        let answer = (suspended.rx_written, suspended.wrote_eof);
        let state = Self::resumed(&mut suspended, false);
        let resume = ResumeInfo {
            id: suspended.id,
            target: suspended.target,
            socket_name: suspended.socket_name,
        };
        streams.insert(
            s,
            self.stream(s, Some(resume), Some(suspended.socket), state),
        );
        Ok(answer)
    }

    /// Replays unacked bytes and starts copying an accepted resumed pipe.
    pub fn start_resumed_accept(self: &Arc<Self>, s: u32, peer_weof: bool) {
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            return;
        };
        let (replay, send_eof) = {
            let state = stream.state.lock().unwrap();
            if state.shut || state.suspended {
                return;
            }
            let replay: Vec<u8> = state.unacked.iter().copied().collect();
            (replay, state.sent_eof && !peer_weof)
        };
        if self.send_replay(s, &replay, send_eof, stream.resume.is_some()) {
            self.drive(&stream);
        }
    }

    fn send_replay(&self, s: u32, replay: &[u8], send_eof: bool, resumable: bool) -> bool {
        for chunk in replay.chunks(CHUNK) {
            let data = STANDARD.encode(chunk);
            if !(self.send)(Pipe::Data { s, data }) {
                if !resumable {
                    self.shut(s, None, false);
                }
                return false;
            }
        }
        if send_eof && !(self.send)(Pipe::Eof { s }) {
            if !resumable {
                self.shut(s, None, false);
            }
            return false;
        }
        true
    }

    /// Joins pipe `s` to its socket and starts copying.
    pub fn start(self: &Arc<Self>, s: u32, socket: UnixStream) {
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            // Shut while it was connecting.
            let _ = socket.shutdown(std::net::Shutdown::Both);
            return;
        };
        self.attach(&stream, socket);
    }

    pub(super) fn attach(self: &Arc<Self>, stream: &Arc<Stream>, socket: UnixStream) {
        let _ = socket.set_nonblocking(true);
        if let Err(socket) = stream.socket.set(socket) {
            let _ = socket.shutdown(std::net::Shutdown::Both);
            return;
        }
        self.drive(stream);
    }

    /// Joins the accepted pipe `s` to the local socket at `path`, once
    /// `header` is written to it: what the socket's server reads first is
    /// this side's. The pipes' thread connects and writes, by [`join_wait`];
    /// a socket missing, refusing, or late shuts the pipe with the reason.
    pub fn join(self: &Arc<Self>, s: u32, path: PathBuf, header: Vec<u8>) {
        self.join_by(s, path, header, Instant::now() + join_wait());
    }

    pub(super) fn join_by(
        self: &Arc<Self>,
        s: u32,
        path: PathBuf,
        header: Vec<u8>,
        deadline: Instant,
    ) {
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            return;
        };
        let join = Join {
            s,
            path,
            header,
            written: 0,
            socket: None,
            deadline,
            again: Instant::now(),
            registered: false,
        };
        let mut polled = self.poll.state.lock().unwrap();
        polled.joining.insert(stream.key, join);
        if !self.run(&mut polled) {
            polled.joining.remove(&stream.key);
            drop(polled);
            self.shut(s, Some("Could not connect".into()), true);
            return;
        }
        drop(polled);
        self.poll.poller.wake();
    }

    /// Hands `stream`'s socket to the pipes' thread, or finishes a pipe both
    /// of whose directions ended already.
    fn drive(self: &Arc<Self>, stream: &Arc<Stream>) {
        let Some(socket) = stream.socket.get() else {
            return;
        };
        let mut polled = self.poll.state.lock().unwrap();
        {
            let mut state = stream.state.lock().unwrap();
            // Shut or suspended sets `shut` or `suspended` before it takes
            // `polled`: seen here, or it finds the pipe driven.
            if state.shut || state.suspended {
                return;
            }
            if state.sent_eof && state.wrote_eof {
                drop((state, polled));
                self.finish(stream);
                return;
            }
            state.driving = true;
            state.readable = true;
            state.writable = true;
            state.marked = true;
        }
        let added = self
            .poll
            .poller
            .add(socket, Event::all(stream.key), PollMode::Edge);
        if added.is_ok() {
            polled.driven.insert(stream.key, stream.clone());
        }
        if added.is_err() || !self.run(&mut polled) {
            drop(polled);
            self.shut(stream.s, Some("Could not start the pipe".into()), true);
            return;
        }
        // Under `polled`, as the thread's check to end reads `dirty`.
        self.poll.dirty.lock().unwrap().push(stream.clone());
        drop(polled);
        self.poll.poller.wake();
    }

    /// Starts the pipes' thread unless it runs, for a pipe being added; false
    /// when it could not.
    fn run(self: &Arc<Self>, polled: &mut Polled) -> bool {
        polled.ended = false;
        if polled.running {
            return true;
        }
        let pipes = self.clone();
        let spawned = vendetta_instance::Builder::new()
            .name("link pipes".into())
            .spawn(move || pipes.copy());
        polled.running = spawned.is_ok();
        polled.running
    }

    /// Takes `stream`'s socket from the pipes' thread, and wakes it: the
    /// last pipe gone, it ends.
    pub(super) fn undrive(&self, stream: &Stream) {
        let driven = self.poll.state.lock().unwrap().driven.remove(&stream.key);
        if let Some(driven) = driven {
            if let Some(socket) = driven.socket.get() {
                self.poll.poller.delete(socket);
            }
            self.poll.poller.wake();
        }
    }

    /// Drops a join under way for `stream`.
    fn unjoin(&self, stream: &Stream) {
        let Some(join) = self.poll.state.lock().unwrap().joining.remove(&stream.key) else {
            return;
        };
        if let (true, Some(socket)) = (join.registered, &join.socket) {
            self.poll.poller.delete(socket);
        }
        // The last join gone, the thread ends.
        self.poll.poller.wake();
    }

    /// Ends pipe `s` both ways, telling the peer when `tell`.
    pub fn shut(&self, s: u32, error: Option<String>, tell: bool) {
        let Some(stream) = self.streams.lock().unwrap().remove(&s) else {
            return;
        };
        self.end(&stream, error, tell);
    }

    /// Ends `stream`, unless its number is another pipe's since.
    pub(super) fn shut_stream(&self, stream: &Stream, error: Option<String>, tell: bool) {
        let removed = {
            let mut streams = self.streams.lock().unwrap();
            match streams.get(&stream.s) {
                Some(open) if std::ptr::eq(open.as_ref(), stream) => streams.remove(&stream.s),
                _ => None,
            }
        };
        if let Some(stream) = removed {
            self.end(&stream, error, tell);
        }
    }

    fn end(&self, stream: &Stream, error: Option<String>, tell: bool) {
        let s = stream.s;
        {
            let mut state = stream.state.lock().unwrap();
            state.shut = true;
            state.driving = false;
        }
        self.undrive(stream);
        self.unjoin(stream);
        if let Some(socket) = stream.socket.get() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
        if tell {
            (self.send)(Pipe::Shut { s, error });
        }
    }

    /// The link ended: every pipe ends with it.
    pub fn shut_all(&self) {
        let open: Vec<u32> = self.streams.lock().unwrap().keys().copied().collect();
        for s in open {
            self.shut(s, None, false);
        }
        self.ended();
    }

    /// Ends the thread once it has no pipe, rather than after its linger: the
    /// link is gone, and the next pipe, if any, starts it again.
    fn ended(&self) {
        self.poll.state.lock().unwrap().ended = true;
        self.poll.poller.wake();
    }

    /// Suspends every pipe on this link without closing resumable sockets,
    /// returning the resumable ones: no thread copies them any more.
    pub fn suspend_all(&self) -> Vec<SuspendedPipe> {
        let streams: Vec<Arc<Stream>> = self
            .streams
            .lock()
            .unwrap()
            .drain()
            .map(|(_, stream)| stream)
            .collect();
        let mut suspended = Vec::new();
        for stream in streams {
            {
                let mut state = stream.state.lock().unwrap();
                state.suspended = true;
                state.driving = false;
            }
            self.undrive(&stream);
            self.unjoin(&stream);
            let mut state = stream.state.lock().unwrap();
            if let Some(info) = &stream.resume
                && !state.shut
                && !(state.sent_eof && state.wrote_eof && state.unacked.is_empty())
                && let Some(socket) = stream.socket.get()
                && let Ok(cloned) = socket.try_clone()
            {
                let _ = cloned.set_nonblocking(false);
                suspended.push(SuspendedPipe {
                    id: info.id.clone(),
                    target: info.target.clone(),
                    socket_name: info.socket_name.clone(),
                    socket: cloned,
                    tx_offset: state.tx_offset,
                    tx_acked: state.tx_acked,
                    rx_written: state.rx_written,
                    sent_eof: state.sent_eof,
                    wrote_eof: state.wrote_eof,
                    unacked: state.unacked.iter().copied().collect(),
                });
            } else {
                state.shut = true;
                if let Some(socket) = stream.socket.get() {
                    let _ = socket.shutdown(std::net::Shutdown::Both);
                }
            }
        }
        self.ended();
        suspended
    }
}

/// How long the pipes' thread outlives its last pipe.
fn linger() -> Duration {
    vendetta_protocol::deadline("PIPES_LINGER", Duration::from_secs(10))
}

/// How long joining a pipe to its local socket may take: a server whose
/// backlog is full, or that stopped reading, holds it no longer.
pub fn join_wait() -> Duration {
    vendetta_protocol::deadline("PIPE_CONNECT", Duration::from_secs(10))
}
