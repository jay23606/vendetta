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
use std::{
    collections::{HashMap, VecDeque},
    io::{ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use vendetta_protocol::poller::{Event, Events, PollMode, Poller};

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
    send: Sender,
    streams: Mutex<HashMap<u32, Arc<Stream>>>,
    /// The next number this end tries for a pipe it opens, within its range.
    next: Mutex<u32>,
    /// Pipes open at once, either end's.
    most: usize,
    /// Keys for the poller, one per pipe.
    keys: AtomicUsize,
    poll: Poll,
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

struct ResumeInfo {
    id: String,
    target: String,
    socket_name: String,
}

struct Stream {
    s: u32,
    /// The poller's key for its socket, never used again by these pipes.
    key: usize,
    resume: Option<ResumeInfo>,
    socket: OnceLock<UnixStream>,
    state: Mutex<State>,
    /// Held by the pipes' thread while it reads or writes the socket, and by
    /// a suspension to wait that out: `state` is held only between, so the
    /// peer's lines never wait on a socket.
    io: Mutex<()>,
}

#[derive(Default)]
struct State {
    /// Sent to the peer, not acked yet.
    in_flight: usize,
    tx_offset: u64,
    tx_acked: u64,
    unacked: VecDeque<u8>,
    rx_written: u64,
    /// The peer's bytes, not written to the socket yet; the first from `written`.
    inbound: VecDeque<Vec<u8>>,
    written: usize,
    inbound_bytes: usize,
    got_eof: bool,
    sent_eof: bool,
    wrote_eof: bool,
    shut: bool,
    suspended: bool,
    pending_resume: bool,
    /// The pipes' thread copies its socket: only it, only under this lock,
    /// so a pipe no longer driven is touched by no one.
    driving: bool,
    /// Its socket's readiness, as the poller last told and the copying since found.
    readable: bool,
    writable: bool,
    /// What the poller watches its socket for, once: only what the copying
    /// waits on. A socket watched for more wakes the thread on every byte
    /// its local end moves, for nothing.
    armed: Interest,
    /// Waiting in the thread's list to be copied.
    marked: bool,
    /// Reading stopped on a full window: acks wake the thread once half of
    /// it is free, so it reads several chunks a wake, not one.
    stalled: bool,
}

/// The pipes' one thread: their sockets, the joins it makes, and the pipes to copy again.
struct Poll {
    poller: Poller,
    state: Mutex<Polled>,
    /// Pipes the peer's lines gave something to do: bytes to write, room to read.
    dirty: Mutex<Vec<Arc<Stream>>>,
}

#[derive(Default)]
struct Polled {
    driven: HashMap<usize, Arc<Stream>>,
    joining: HashMap<usize, Join>,
    /// The thread runs.
    running: bool,
}

/// A pipe joining its local socket: connecting, then writing its header.
struct Join {
    s: u32,
    path: PathBuf,
    header: Vec<u8>,
    written: usize,
    socket: Option<UnixStream>,
    deadline: Instant,
    /// When to try again; waiting on the socket, its deadline.
    again: Instant,
    registered: bool,
}

/// Readiness a pipe's socket is watched for.
#[derive(Clone, Copy, Default, PartialEq)]
struct Interest {
    read: bool,
    write: bool,
}

/// What one turn of copying sends the peer, once the pipe's lock is let go.
enum Out {
    /// The chunk read into the thread's buffer, this long.
    Data(usize),
    Ack(u64),
    Eof,
}

impl Pipes {
    pub fn new(side: Side, send: Sender) -> Arc<Self> {
        Self::with_most(side, send, MAX_PIPES)
    }

    /// Pipes taking at most `most` open at once; both ends of a link take the same.
    pub fn with_most(side: Side, send: Sender, most: usize) -> Arc<Self> {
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
            io: Mutex::new(()),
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

    fn attach(self: &Arc<Self>, stream: &Arc<Stream>, socket: UnixStream) {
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

    fn join_by(self: &Arc<Self>, s: u32, path: PathBuf, header: Vec<u8>, deadline: Instant) {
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
            .add(socket, Event::none(stream.key), PollMode::Oneshot);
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

    /// Starts the pipes' thread unless it runs; false when it could not.
    fn run(self: &Arc<Self>, polled: &mut Polled) -> bool {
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
    fn undrive(&self, stream: &Stream) {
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
    fn shut_stream(&self, stream: &Stream, error: Option<String>, tell: bool) {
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
            // A copy under way finishes, and counts, before the snapshot.
            drop(stream.io.lock().unwrap());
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
        suspended
    }

    /// One line from the peer. A peer that sends past its window, or what is
    /// not base64, loses the pipe.
    pub fn receive(&self, pipe: Pipe) {
        let s = match &pipe {
            Pipe::Data { s, .. } | Pipe::Ack { s, .. } | Pipe::Eof { s } | Pipe::Shut { s, .. } => {
                *s
            }
        };
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            // Shut already; its last lines may still come.
            return;
        };
        let mut state = stream.state.lock().unwrap();
        // Whether the pipes' thread has something new to do: one it still
        // has, or its socket's next readiness, wakes it anyway.
        let wake = match pipe {
            Pipe::Data { data, .. } => match STANDARD.decode(data.as_bytes()) {
                Ok(bytes) if !state.got_eof && state.inbound_bytes + bytes.len() <= WINDOW => {
                    state.inbound_bytes += bytes.len();
                    state.inbound.push_back(bytes);
                    state.writable
                }
                _ => {
                    drop(state);
                    self.shut(s, Some("The pipe's peer broke its window".into()), true);
                    return;
                }
            },
            Pipe::Ack { n, .. } => {
                let ack = usize::try_from(n)
                    .unwrap_or(usize::MAX)
                    .min(state.in_flight);
                state.tx_acked += ack as u64;
                state.unacked.drain(..ack);
                state.in_flight = state.unacked.len();
                // Stalled, the copying waits on the window alone: no
                // readiness wakes it. Half the window still in flight keeps
                // the peer busy meanwhile.
                let wake = state.stalled && state.in_flight <= WINDOW / 2;
                if wake {
                    state.stalled = false;
                }
                wake && !state.sent_eof
            }
            Pipe::Eof { .. } => {
                state.got_eof = true;
                true
            }
            Pipe::Shut { .. } => {
                drop(state);
                self.shut(s, None, false);
                return;
            }
        };
        if wake && state.driving && !state.marked {
            state.marked = true;
            // Under `state`: a shut, which clears `driving` first, then wakes
            // the thread, finds this entry in `dirty` when the thread ends.
            self.poll.dirty.lock().unwrap().push(stream.clone());
            drop(state);
            self.poll.poller.wake();
        }
    }

    /// Removes a pipe both of whose directions ended.
    fn finish(&self, stream: &Stream) {
        let done = {
            let mut state = stream.state.lock().unwrap();
            let done = state.sent_eof && state.wrote_eof && !state.shut && !state.suspended;
            if done {
                state.driving = false;
            }
            done
        };
        if done {
            self.undrive(stream);
            let mut streams = self.streams.lock().unwrap();
            if streams
                .get(&stream.s)
                .is_some_and(|open| std::ptr::eq(open.as_ref(), stream))
            {
                streams.remove(&stream.s);
            }
        }
    }

    /// The pipes' thread: copies every driven pipe's socket as it is ready
    /// and the peer has room, and joins pipes to their sockets. It runs
    /// while any pipe is driven or joining.
    fn copy(self: Arc<Self>) {
        let mut events = Events::new();
        let mut buffer = vec![0u8; CHUNK];
        let mut out = Vec::new();
        loop {
            let wait = self.next_join();
            self.poll.poller.wait(&mut events, wait);
            for event in events.iter() {
                let (stream, joining) = {
                    let polled = self.poll.state.lock().unwrap();
                    (
                        polled.driven.get(&event.key).cloned(),
                        polled.joining.contains_key(&event.key),
                    )
                };
                if joining {
                    self.join_step(event.key);
                } else if let Some(stream) = stream {
                    {
                        let mut state = stream.state.lock().unwrap();
                        // Fired once: watched for nothing until armed again.
                        state.armed = Interest::default();
                        state.readable |= event.readable;
                        state.writable |= event.writable;
                    }
                    self.turn(&stream, &mut buffer, &mut out);
                }
            }
            let dirty = std::mem::take(&mut *self.poll.dirty.lock().unwrap());
            for stream in dirty {
                self.turn(&stream, &mut buffer, &mut out);
            }
            let now = Instant::now();
            let due: Vec<usize> = (self.poll.state.lock().unwrap().joining.iter())
                .filter(|(_, join)| join.again.min(join.deadline) <= now)
                .map(|(key, _)| *key)
                .collect();
            for key in due {
                self.join_step(key);
            }
            let mut polled = self.poll.state.lock().unwrap();
            if polled.driven.is_empty() && polled.joining.is_empty() {
                // Nothing driven: what is left in `dirty` was shut since,
                // and no pipe is pushed again until one is driven.
                self.poll.dirty.lock().unwrap().clear();
                polled.running = false;
                return;
            }
        }
    }

    /// How long the thread may wait before a join must try again or ends.
    fn next_join(&self) -> Option<Duration> {
        let polled = self.poll.state.lock().unwrap();
        let next = polled
            .joining
            .values()
            .map(|join| join.again.min(join.deadline))
            .min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }

    /// Copies what `stream`'s socket and the peer allow now, telling the peer
    /// of each chunk as it is read, as a pipe's own thread would.
    fn turn(&self, stream: &Arc<Stream>, buffer: &mut [u8], out: &mut Vec<Out>) {
        let s = stream.s;
        let mut first = true;
        // Bytes moved this turn: past a window, the pipe waits its turn
        // again, so one busy pipe holds up no other.
        let mut moved = 0;
        loop {
            out.clear();
            let (copied, more, done) = {
                let _io = stream.io.lock().unwrap();
                {
                    let mut state = stream.state.lock().unwrap();
                    if first {
                        state.marked = false;
                        first = false;
                    }
                    if !state.driving {
                        return;
                    }
                }
                let Some(socket) = stream.socket.get() else {
                    return;
                };
                let mut copied = Self::copy_ready(stream, socket, buffer, out);
                let mut state = stream.state.lock().unwrap();
                let more = matches!(copied, Ok(true))
                    && state.readable
                    && !state.sent_eof
                    && state.in_flight < WINDOW;
                if !more && copied.is_ok() && state.driving {
                    // Unwatched, a pipe that waits on its socket would wait for ever.
                    copied = self.arm(&mut state, socket, stream.key).map(|()| false);
                }
                (copied, more, state.sent_eof && state.wrote_eof)
            };
            if let Err(error) = copied {
                self.shut_stream(stream, Some(error.to_string()), true);
                return;
            }
            for line in out.drain(..) {
                let line = match line {
                    Out::Data(read) => {
                        moved += read;
                        Pipe::Data {
                            s,
                            data: STANDARD.encode(&buffer[..read]),
                        }
                    }
                    Out::Ack(n) => {
                        moved += n as usize;
                        Pipe::Ack { s, n }
                    }
                    Out::Eof => Pipe::Eof { s },
                };
                if !(self.send)(line) {
                    if stream.resume.is_some() {
                        // The link is going: its suspension takes the pipe as it is.
                        stream.state.lock().unwrap().driving = false;
                        self.undrive(stream);
                    } else {
                        self.shut_stream(stream, None, false);
                    }
                    return;
                }
            }
            if done {
                self.finish(stream);
                return;
            }
            if !more {
                return;
            }
            if moved >= WINDOW {
                let mut state = stream.state.lock().unwrap();
                if state.driving && !state.marked {
                    state.marked = true;
                    self.poll.dirty.lock().unwrap().push(stream.clone());
                    drop(state);
                    self.poll.poller.wake();
                }
                return;
            }
        }
    }

    /// Watches `socket` for what its copying now waits on: reading once it
    /// would block with room in the window, writing once a write would block.
    /// The peer's lines wake the thread for the rest.
    fn arm(&self, state: &mut State, socket: &UnixStream, key: usize) -> std::io::Result<()> {
        let wanted = Interest {
            read: !state.readable && !state.sent_eof && state.in_flight < WINDOW,
            write: !state.writable && !state.inbound.is_empty(),
        };
        if wanted == state.armed || wanted == Interest::default() {
            return Ok(());
        }
        let interest = match (wanted.read, wanted.write) {
            (true, true) => Event::all(key),
            (true, false) => Event::readable(key),
            _ => Event::writable(key),
        };
        // Readiness already there is reported at once.
        self.poll
            .poller
            .modify(socket, interest, PollMode::Oneshot)?;
        state.armed = wanted;
        Ok(())
    }

    /// Writes the peer's bytes as far as the socket takes them without
    /// blocking, then reads one chunk into `buffer` as the window lets:
    /// whether it read one. Under `stream.io`; `stream.state` is taken only
    /// between the calls, so the peer's lines never wait on the socket.
    fn copy_ready(
        stream: &Stream,
        mut socket: &UnixStream,
        buffer: &mut [u8],
        out: &mut Vec<Out>,
    ) -> std::io::Result<bool> {
        let mut written = 0;
        loop {
            // Only this thread takes from `inbound`: the chunk goes back in front.
            let (chunk, at) = {
                let mut state = stream.state.lock().unwrap();
                if !state.writable {
                    break;
                }
                match state.inbound.pop_front() {
                    Some(chunk) => (chunk, state.written),
                    None => break,
                }
            };
            let wrote = socket.write(&chunk[at..]);
            let mut state = stream.state.lock().unwrap();
            match wrote {
                Ok(0) => {
                    state.inbound.push_front(chunk);
                    return Err(ErrorKind::WriteZero.into());
                }
                Ok(wrote) => {
                    written += wrote;
                    state.written += wrote;
                    state.inbound_bytes -= wrote;
                    state.rx_written += wrote as u64;
                    if state.written == chunk.len() {
                        state.written = 0;
                    } else {
                        state.inbound.push_front(chunk);
                    }
                }
                Err(error) => {
                    state.inbound.push_front(chunk);
                    match error.kind() {
                        ErrorKind::WouldBlock => state.writable = false,
                        ErrorKind::Interrupted => {}
                        _ => return Err(error),
                    }
                }
            }
        }
        if written > 0 {
            out.push(Out::Ack(written as u64));
        }
        let room = {
            let mut state = stream.state.lock().unwrap();
            if state.inbound.is_empty() && state.got_eof && !state.wrote_eof {
                let _ = socket.shutdown(std::net::Shutdown::Write);
                state.wrote_eof = true;
            }
            state.stalled = state.in_flight >= WINDOW;
            if !state.readable || state.sent_eof || state.stalled {
                return Ok(false);
            }
            // Acks only make more room meanwhile.
            (WINDOW - state.in_flight).min(CHUNK)
        };
        loop {
            let read = socket.read(&mut buffer[..room]);
            let mut state = stream.state.lock().unwrap();
            return match read {
                Ok(0) => {
                    state.sent_eof = true;
                    out.push(Out::Eof);
                    Ok(false)
                }
                Ok(read) => {
                    // Counted even if a suspension came meanwhile: it replays them.
                    state.tx_offset += read as u64;
                    state.unacked.extend(&buffer[..read]);
                    state.in_flight = state.unacked.len();
                    // The read that fills the window stalls it.
                    state.stalled = state.in_flight >= WINDOW;
                    out.push(Out::Data(read));
                    Ok(true)
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    state.readable = false;
                    Ok(false)
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => Err(error),
            };
        }
    }

    /// Takes join `key` a step: connects, writes its header, starts the pipe
    /// once both are done, or shuts it past its deadline.
    fn join_step(self: &Arc<Self>, key: usize) {
        let Some(mut join) = self.poll.state.lock().unwrap().joining.remove(&key) else {
            return;
        };
        let stepped = self.join_ready(key, &mut join);
        let unregister = |join: &Join| {
            if let (true, Some(socket)) = (join.registered, &join.socket) {
                self.poll.poller.delete(socket);
            }
        };
        match stepped {
            Ok(true) => {
                unregister(&join);
                let socket = join.socket.take().expect("a joined socket");
                match self.joined(join.s, key) {
                    Some(stream) => self.attach(&stream, socket),
                    None => {
                        let _ = socket.shutdown(std::net::Shutdown::Both);
                    }
                }
            }
            Ok(false) => {
                let mut polled = self.poll.state.lock().unwrap();
                // Shut meanwhile: the shut found no join to drop.
                if self.joined(join.s, key).is_some() {
                    polled.joining.insert(key, join);
                } else {
                    drop(polled);
                    unregister(&join);
                }
            }
            Err(error) => {
                unregister(&join);
                self.shut(join.s, Some(error.to_string()), true);
            }
        }
    }

    /// Pipe `s`, still the one join `key` joins: its number may be another's since.
    fn joined(&self, s: u32, key: usize) -> Option<Arc<Stream>> {
        let streams = self.streams.lock().unwrap();
        streams.get(&s).filter(|stream| stream.key == key).cloned()
    }

    /// Whether `join` connected and wrote its header; an error once it
    /// cannot, or its deadline passed.
    fn join_ready(&self, key: usize, join: &mut Join) -> std::io::Result<bool> {
        vendetta_protocol::bounded::remaining(join.deadline)?;
        if join.socket.is_none() {
            match vendetta_protocol::bounded::try_connect(&join.path)? {
                Some(socket) => join.socket = Some(socket),
                None => {
                    join.again = Instant::now() + vendetta_protocol::bounded::CONNECT_AGAIN;
                    return Ok(false);
                }
            }
        }
        let mut socket = join.socket.as_ref().expect("a connected socket");
        while join.written < join.header.len() {
            match socket.write(&join.header[join.written..]) {
                Ok(0) => return Err(ErrorKind::WriteZero.into()),
                Ok(wrote) => join.written += wrote,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if !join.registered {
                        self.poll
                            .poller
                            .add(socket, Event::writable(key), PollMode::Edge)?;
                        join.registered = true;
                    }
                    join.again = join.deadline;
                    return Ok(false);
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }
}

/// How long joining a pipe to its local socket may take: a server whose
/// backlog is full, or that stopped reading, holds it no longer.
pub fn join_wait() -> Duration {
    vendetta_protocol::deadline("PIPE_CONNECT", Duration::from_secs(10))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::net::UnixListener,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc,
        },
        time::{Duration, Instant},
    };

    /// Two ends joined by in-memory lines, as a link joins them. Lines stop
    /// once `cut` is set, as when a link ends.
    struct Pair {
        near: Arc<Pipes>,
        far: Arc<Pipes>,
        cut: Arc<AtomicBool>,
        /// The most bytes either end held for its socket at once.
        held: Arc<AtomicUsize>,
    }

    fn wire(cut: Arc<AtomicBool>) -> (Sender, mpsc::Receiver<Pipe>) {
        let (sender, lines) = mpsc::channel();
        let sender = Mutex::new(sender);
        (
            Box::new(move |pipe| {
                !cut.load(Ordering::Acquire) && sender.lock().unwrap().send(pipe).is_ok()
            }),
            lines,
        )
    }

    fn deliver(lines: mpsc::Receiver<Pipe>, to: Arc<Pipes>, held: Arc<AtomicUsize>) {
        vendetta_instance::spawn(move || {
            for line in lines {
                // Each line goes through its wire form, as on a link.
                let line: Pipe =
                    serde_json::from_slice(&serde_json::to_vec(&line).unwrap()).unwrap();
                to.receive(line);
                let most = to
                    .streams
                    .lock()
                    .unwrap()
                    .values()
                    .map(|stream| stream.state.lock().unwrap().inbound_bytes)
                    .max()
                    .unwrap_or(0);
                held.fetch_max(most, Ordering::AcqRel);
            }
        });
    }

    /// Both ends, the server, and every client live in this one process:
    /// several hundred descriptors, past macOS's default soft limit of 256.
    fn raise_open_files() {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes one rlimit into `limit`; setrlimit reads it.
        unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
            // macOS refuses more than OPEN_MAX (`<sys/syslimits.h>`).
            let wanted = limit.rlim_max.min(10_240);
            if limit.rlim_cur < wanted {
                limit.rlim_cur = wanted;
                assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
            }
        }
    }

    fn pair() -> Pair {
        let cut = Arc::new(AtomicBool::new(false));
        let held = Arc::new(AtomicUsize::new(0));
        let (to_far, far_lines) = wire(cut.clone());
        let (to_near, near_lines) = wire(cut.clone());
        let near = Pipes::new(Side::Dialer, to_far);
        let far = Pipes::new(Side::Listener, to_near);
        deliver(far_lines, far.clone(), held.clone());
        deliver(near_lines, near.clone(), held.clone());
        Pair {
            near,
            far,
            cut,
            held,
        }
    }

    /// A server that echoes each connection, then half-closes after the client did.
    fn echo(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("echo.sock");
        let listener = UnixListener::bind(&path).unwrap();
        vendetta_instance::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                vendetta_instance::spawn(move || {
                    let mut writer = stream.try_clone().unwrap();
                    let _ = std::io::copy(&mut stream, &mut writer);
                    let _ = writer.shutdown(std::net::Shutdown::Write);
                });
            }
        });
        path
    }

    /// One connection carried from the end that opens it to the other, which
    /// joins it to `server`: its number and the client's end.
    fn connect_from(
        opener: &Arc<Pipes>,
        acceptor: &Arc<Pipes>,
        server: &std::path::Path,
    ) -> (u32, UnixStream) {
        let (client, near_end) = UnixStream::pair().unwrap();
        // Before any cut: macOS refuses socket options once the peer is gone.
        client
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let s = opener.open().unwrap();
        acceptor.accept(s).unwrap();
        opener.start(s, near_end);
        acceptor.start(s, UnixStream::connect(server).unwrap());
        (s, client)
    }

    fn connect(pair: &Pair, server: &std::path::Path) -> UnixStream {
        connect_from(&pair.near, &pair.far, server).1
    }

    fn pattern(seed: u32, size: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        (0..size)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < deadline, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn many_connections_at_once_each_carry_their_own_bytes_both_ways() {
        raise_open_files();
        let dir = tempfile::tempdir().unwrap();
        let server = echo(dir.path());
        let pair = pair();
        // Either end opens them: half each, numbered apart.
        let connected: Vec<_> = (0..MAX_PIPES)
            .map(|n| {
                if n % 2 == 0 {
                    connect_from(&pair.near, &pair.far, &server)
                } else {
                    connect_from(&pair.far, &pair.near, &server)
                }
            })
            .collect();
        let mut numbers: Vec<u32> = connected.iter().map(|(s, _)| *s).collect();
        numbers.sort_unstable();
        numbers.dedup();
        assert_eq!(numbers.len(), MAX_PIPES);
        // One more than the link carries is refused at once, by either end.
        assert!(pair.near.open().is_err());
        assert!(pair.far.open().is_err());
        assert!(pair.far.accept(MAX_PIPES as u32 * 2).is_err());
        let clients: Vec<_> = connected
            .into_iter()
            .map(|(s, client)| {
                vendetta_instance::spawn(move || {
                    let sent = pattern(s, 64 * 1024 + (s % 64) as usize * 4099);
                    let mut writer = client.try_clone().unwrap();
                    let body = sent.clone();
                    let writing = vendetta_instance::spawn(move || {
                        writer.write_all(&body).unwrap();
                        // Half-close: the echo still answers everything after it.
                        writer.shutdown(std::net::Shutdown::Write).unwrap();
                    });
                    let mut echoed = Vec::new();
                    (&client).read_to_end(&mut echoed).unwrap();
                    writing.join().unwrap();
                    assert!(echoed == sent, "connection {s} got other bytes back");
                })
            })
            .collect();
        for client in clients {
            client.join().unwrap();
        }
        // Both ways ended on both ends: nothing left open.
        wait_until("pipes removed", || {
            pair.near.is_empty() && pair.far.is_empty()
        });
        assert!(pair.held.load(Ordering::Acquire) <= WINDOW);
    }

    #[test]
    fn a_reader_that_stops_holds_back_its_sender_within_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slow.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let pair = pair();
        let client = connect(&pair, &path);
        let (server, _) = listener.accept().unwrap();
        // The client writes far more than the window and the sockets hold;
        // the server reads nothing yet.
        let total = 16 * 1024 * 1024;
        let writing = {
            let mut client = client.try_clone().unwrap();
            vendetta_instance::spawn(move || client.write_all(&pattern(1, total)).unwrap())
        };
        // sleep-ok: a window in which a sender not held back would finish its 16 MiB.
        std::thread::sleep(Duration::from_millis(500));
        assert!(!writing.is_finished(), "the sender was not held back");
        assert!(pair.held.load(Ordering::Acquire) <= WINDOW);
        // Read now: everything arrives, in order.
        let mut got = vec![0; total];
        (&server).read_exact(&mut got).unwrap();
        writing.join().unwrap();
        assert!(got == pattern(1, total));
        assert!(pair.held.load(Ordering::Acquire) <= WINDOW);
    }

    #[test]
    fn a_peer_gone_ends_every_connection() {
        let dir = tempfile::tempdir().unwrap();
        let server = echo(dir.path());
        let pair = pair();
        let clients: Vec<_> = (0..8).map(|_| connect(&pair, &server)).collect();
        for client in &clients {
            (&*client).write_all(b"ping").unwrap();
            let mut answer = [0; 4];
            (&*client).read_exact(&mut answer).unwrap();
        }
        // The link ends: no more lines, and each end shuts what it holds.
        pair.cut.store(true, Ordering::Release);
        pair.near.shut_all();
        pair.far.shut_all();
        for client in &clients {
            let mut rest = Vec::new();
            assert_eq!((&*client).read_to_end(&mut rest).unwrap(), 0);
        }
        assert_eq!((pair.near.len(), pair.far.len()), (0, 0));
    }

    #[test]
    fn a_shut_from_the_peer_or_a_refused_connect_ends_the_client() {
        let dir = tempfile::tempdir().unwrap();
        let server = echo(dir.path());
        let pair = pair();
        let (s, client) = connect_from(&pair.near, &pair.far, &server);
        pair.far.shut(s, Some("gone".into()), true);
        let mut rest = Vec::new();
        assert_eq!((&client).read_to_end(&mut rest).unwrap(), 0);
        wait_until("near shut", || pair.near.is_empty());
        // Opened near, never connected far: the far end says so.
        let (client, near_end) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let s = pair.near.open().unwrap();
        pair.near.start(s, near_end);
        (pair.far.send)(Pipe::Shut {
            s,
            error: Some("No such socket".into()),
        });
        assert_eq!((&client).read_to_end(&mut rest).unwrap(), 0);
    }

    #[test]
    fn a_peer_past_its_window_loses_the_pipe() {
        let pair = pair();
        let s = pair.near.open().unwrap();
        let big = STANDARD.encode(vec![0; WINDOW + 1]);
        pair.near.receive(Pipe::Data { s, data: big });
        assert_eq!(pair.near.len(), 0);
        let s = pair.near.open().unwrap();
        pair.near.receive(Pipe::Data {
            s,
            data: "not base64!".into(),
        });
        assert_eq!(pair.near.len(), 0);
    }

    #[test]
    fn each_end_opens_only_in_its_own_range() {
        let pair = pair();
        let near = pair.near.open().unwrap();
        let far = pair.far.open().unwrap();
        assert!(Side::Dialer.owns(near) && Side::Listener.owns(far));
        // A peer may not claim a number of this end's.
        assert!(pair.near.accept(near + 1).is_err());
        assert!(pair.far.accept(far + 1).is_err());
        pair.near.accept(far).unwrap();
        pair.far.accept(near).unwrap();
        assert!(pair.far.accept(near).is_err(), "accepted twice");
    }

    #[test]
    fn lines_have_their_documented_shape() {
        assert_eq!(
            serde_json::to_value(Pipe::Data {
                s: 1,
                data: "aGk=".into()
            })
            .unwrap(),
            serde_json::json!({"data": {"s": 1, "data": "aGk="}})
        );
        assert_eq!(
            serde_json::to_value(Pipe::Shut { s: 2, error: None }).unwrap(),
            serde_json::json!({"shut": {"s": 2}})
        );
        assert!(serde_json::from_value::<Pipe>(serde_json::json!({"ack": {"s": 1}})).is_err());
    }

    #[test]
    fn a_resumable_pipe_survives_link_suspension_and_resumption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slow-echo.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let pair1 = pair();
        let (client, near_end) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let s1 = pair1
            .near
            .open_resumable("pipe-1".into(), "host".into(), "claude.sock".into())
            .unwrap();
        pair1
            .far
            .accept_resumable(s1, "pipe-1".into(), "host".into(), "claude.sock".into())
            .unwrap();
        pair1.near.start(s1, near_end);
        let far_end = UnixStream::connect(&path).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        pair1.far.start(s1, far_end);

        // First half of the stream before suspension.
        let part1 = pattern(11, 400 * 1024);
        (&client).write_all(&part1).unwrap();
        let mut echoed1 = vec![0u8; part1.len()];
        let echo_thread = vendetta_instance::spawn(move || {
            let mut buf = [0u8; 32 * 1024];
            loop {
                match server.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if server.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = server.shutdown(std::net::Shutdown::Write);
        });
        (&client).read_exact(&mut echoed1).unwrap();
        assert_eq!(echoed1, part1);

        // Start sending part2 while suspending both ends mid-flight.
        let part2 = pattern(22, 512 * 1024);
        let mut writer = client.try_clone().unwrap();
        let part2_send = part2.clone();
        let writing = vendetta_instance::spawn(move || {
            writer.write_all(&part2_send).unwrap();
            writer.shutdown(std::net::Shutdown::Write).unwrap();
        });
        // Wait until some bytes of part2 have entered the pipe before suspending.
        wait_until("part2 bytes entered pipe", || {
            pair1
                .near
                .streams
                .lock()
                .unwrap()
                .get(&s1)
                .is_some_and(|st| st.state.lock().unwrap().tx_offset > part1.len() as u64)
        });
        pair1.cut.store(true, Ordering::Release);
        let mut near_suspended = pair1.near.suspend_all();
        let mut far_suspended = pair1.far.suspend_all();
        assert_eq!(near_suspended.len(), 1);
        assert_eq!(far_suspended.len(), 1);

        // Resume on a brand-new Pipes pair (even through into_parts/from_parts!).
        let (near_meta, near_sock) = near_suspended.pop().unwrap().into_parts();
        let near_restored = SuspendedPipe::from_parts(near_meta, near_sock).unwrap();
        let (far_meta, far_sock) = far_suspended.pop().unwrap().into_parts();
        let far_restored = SuspendedPipe::from_parts(far_meta, far_sock).unwrap();

        let pair2 = pair();
        let s2 = pair2.near.open_resuming(near_restored).unwrap();
        let near_rx = pair2
            .near
            .streams
            .lock()
            .unwrap()
            .get(&s2)
            .unwrap()
            .state
            .lock()
            .unwrap()
            .rx_written;
        let near_weof = pair2
            .near
            .streams
            .lock()
            .unwrap()
            .get(&s2)
            .unwrap()
            .state
            .lock()
            .unwrap()
            .wrote_eof;
        let (far_rx, far_weof) = pair2
            .far
            .resume_accept(s2, far_restored, near_rx, near_weof)
            .unwrap();
        pair2.far.start_resumed_accept(s2, near_weof);
        pair2.near.finish_resume_open(s2, far_rx, far_weof);

        writing.join().unwrap();
        let mut echoed2 = Vec::new();
        (&client).read_to_end(&mut echoed2).unwrap();
        assert_eq!(echoed2.len(), part2.len());
        assert!(echoed2 == part2, "resumed stream corrupted bytes");
        echo_thread.join().unwrap();
        wait_until("resumed pipes finished", || {
            pair2.near.is_empty() && pair2.far.is_empty()
        });
    }

    #[test]
    fn reopen_pending_resume_only_when_unstarted() {
        let pair1 = pair();
        let (mut client, near_sock) = UnixStream::pair().unwrap();
        let s1 = pair1
            .near
            .open_resumable("pipe-unstarted".into(), "host".into(), "claude.sock".into())
            .unwrap();
        pair1.near.start(s1, near_sock);
        client.write_all(b"POST /v1/messages").unwrap();
        wait_until("unacked queued", || {
            pair1
                .near
                .streams
                .lock()
                .unwrap()
                .get(&s1)
                .is_some_and(|st| st.state.lock().unwrap().tx_offset > 0)
        });
        pair1.cut.store(true, Ordering::Release);
        let mut suspended = pair1.near.suspend_all();
        assert_eq!(suspended.len(), 1);

        let pair2 = pair();
        let s2 = pair2.near.open_resuming(suspended.pop().unwrap()).unwrap();
        assert_eq!(
            pair2.near.reopen_pending_resume(s2),
            Some(("pipe-unstarted".into(), "host".into(), "claude.sock".into()))
        );
        // Once resumed/reopened, pending_resume clears and it cannot reopen again.
        pair2.far.accept(s2).unwrap();
        let (far_sock, mut server) = UnixStream::pair().unwrap();
        pair2.far.start(s2, far_sock);
        pair2.near.finish_resume_open(s2, 0, false);
        assert_eq!(pair2.near.reopen_pending_resume(s2), None);
        let mut buf = [0u8; 32];
        let n = server.read(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"POST /v1/messages");
        drop(client);
        drop(server);
        wait_until("reopened pipe finished", || {
            pair2.near.is_empty() && pair2.far.is_empty()
        });
    }

    /// Threads of this process named `name`.
    #[cfg(target_os = "linux")]
    fn threads(name: &str) -> usize {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .filter(|comm| comm.trim_end() == name)
            .count()
    }

    /// A pipe opened near whose far end is not joined yet: its number and the client's end.
    fn half_open(pair: &Pair) -> (u32, UnixStream) {
        let (client, near_end) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let s = pair.near.open().unwrap();
        pair.far.accept(s).unwrap();
        pair.near.start(s, near_end);
        (s, client)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn one_thread_on_each_end_copies_every_pipe_and_ends_with_the_last() {
        raise_open_files();
        let dir = tempfile::tempdir().unwrap();
        let server = echo(dir.path());
        let pair = pair();
        let clients: Vec<_> = (0..MAX_PIPES).map(|_| connect(&pair, &server)).collect();
        for client in &clients {
            (&*client).write_all(b"ping").unwrap();
            let mut answer = [0; 4];
            (&*client).read_exact(&mut answer).unwrap();
        }
        assert_eq!(threads("link pipes"), 2, "one per end");
        assert_eq!(threads("pipe connect"), 0);
        drop(clients);
        wait_until("pipes removed", || {
            pair.near.is_empty() && pair.far.is_empty()
        });
        wait_until("the threads ended", || threads("link pipes") == 0);
    }

    /// Four pipes carrying bytes, two of them resumable, and the clients' ends.
    #[cfg(target_os = "linux")]
    fn busy(pair: &Pair, server: &std::path::Path) -> Vec<(u32, UnixStream)> {
        let carried: Vec<_> = (0..4)
            .map(|n| {
                if n % 2 == 0 {
                    return connect_from(&pair.near, &pair.far, server);
                }
                let (client, near_end) = UnixStream::pair().unwrap();
                let id = format!("pipe-{n}");
                let s = pair
                    .near
                    .open_resumable(id.clone(), "host".into(), "echo.sock".into())
                    .unwrap();
                pair.far
                    .accept_resumable(s, id, "host".into(), "echo.sock".into())
                    .unwrap();
                pair.near.start(s, near_end);
                pair.far.start(s, UnixStream::connect(server).unwrap());
                (s, client)
            })
            .collect();
        for (_, client) in &carried {
            (&*client).write_all(b"ping").unwrap();
            let mut answer = [0; 4];
            (&*client).read_exact(&mut answer).unwrap();
        }
        assert_eq!(threads("link pipes"), 2);
        carried
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_threads_end_with_the_last_pipe_however_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let server = echo(dir.path());
        let ended = || wait_until("the threads ended", || threads("link pipes") == 0);
        // The link ends: each end shuts what it holds.
        let ends = pair();
        let _clients = busy(&ends, &server);
        ends.cut.store(true, Ordering::Release);
        ends.near.shut_all();
        ends.far.shut_all();
        ended();
        // The link is replaced: each end suspends what it holds.
        let ends = pair();
        let _clients = busy(&ends, &server);
        ends.cut.store(true, Ordering::Release);
        assert_eq!(ends.near.suspend_all().len(), 2);
        assert_eq!(ends.far.suspend_all().len(), 2);
        ended();
        // The peer shuts each pipe: the last one's shut comes from its line.
        let ends = pair();
        let clients = busy(&ends, &server);
        for (s, _) in &clients {
            ends.near.shut(*s, None, true);
        }
        wait_until("both ends shut", || {
            ends.near.is_empty() && ends.far.is_empty()
        });
        ended();
    }

    #[test]
    fn a_join_writes_its_header_before_the_pipes_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let pair = pair();
        let (s, client) = half_open(&pair);
        // The client speaks before the far end joins: its bytes wait.
        (&client).write_all(b"hello").unwrap();
        pair.far.join(s, path, b"HEADER\n".to_vec());
        let (server, _) = listener.accept().unwrap();
        let mut got = [0; 12];
        (&server).read_exact(&mut got).unwrap();
        assert_eq!(&got, b"HEADER\nhello");
        (&server).write_all(b"answer").unwrap();
        let mut answer = [0; 6];
        (&client).read_exact(&mut answer).unwrap();
        assert_eq!(&answer, b"answer");
    }

    #[test]
    fn a_join_that_cannot_finish_by_its_deadline_shuts_the_pipe() {
        let dir = tempfile::tempdir().unwrap();
        let pair = pair();
        // No socket there: at once.
        let (s, client) = half_open(&pair);
        pair.far
            .join(s, dir.path().join("missing.sock"), Vec::new());
        assert_eq!((&client).read_to_end(&mut Vec::new()).unwrap(), 0);
        // A server that takes the connection and never reads a header larger
        // than the socket holds: by the deadline.
        let path = dir.path().join("deaf.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (s, client) = half_open(&pair);
        let started = Instant::now();
        let wait = Duration::from_millis(300);
        pair.far
            .join_by(s, path.clone(), vec![0; 16 << 20], started + wait);
        let (_deaf, _) = listener.accept().unwrap();
        assert_eq!((&client).read_to_end(&mut Vec::new()).unwrap(), 0);
        assert!(started.elapsed() >= wait);
        wait_until("both ends shut", || {
            pair.near.is_empty() && pair.far.is_empty()
        });
        #[cfg(target_os = "linux")]
        assert_eq!(threads("pipe connect"), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_join_to_a_full_backlog_tries_again_until_its_deadline() {
        use rustix::net::{AddressFamily, SocketAddrUnix, SocketType, bind, listen, socket};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("busy.sock");
        // A server that accepts nothing, its backlog full.
        let listener = socket(AddressFamily::UNIX, SocketType::STREAM, None).unwrap();
        bind(&listener, &SocketAddrUnix::new(&path).unwrap()).unwrap();
        listen(&listener, 0).unwrap();
        let mut waiting = Vec::new();
        while let Some(stream) = vendetta_protocol::bounded::try_connect(&path).unwrap() {
            waiting.push(stream);
        }
        let pair = pair();
        let (s, client) = half_open(&pair);
        let started = Instant::now();
        let wait = Duration::from_millis(300);
        pair.far
            .join_by(s, path.clone(), Vec::new(), started + wait);
        assert_eq!((&client).read_to_end(&mut Vec::new()).unwrap(), 0);
        assert!(started.elapsed() >= wait);
        // Room again: the next join connects.
        drop(waiting);
        drop(listener);
        let server = echo(dir.path());
        let (s, client) = half_open(&pair);
        pair.far.join(s, server, Vec::new());
        (&client).write_all(b"ping").unwrap();
        let mut answer = [0; 4];
        (&client).read_exact(&mut answer).unwrap();
    }

    #[test]
    fn a_slow_reader_gets_a_long_answer_after_its_question_ended() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("answer.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let pair = pair();
        let client = connect(&pair, &path);
        let (server, _) = listener.accept().unwrap();
        let answer = pattern(5, 8 << 20);
        let serving = {
            let answer = answer.clone();
            vendetta_instance::spawn(move || {
                let mut question = Vec::new();
                (&server).read_to_end(&mut question).unwrap();
                assert_eq!(question, b"question");
                (&server).write_all(&answer).unwrap();
            })
        };
        (&client).write_all(b"question").unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        // A reader slower than the pipe: a little at a time.
        let mut got = Vec::new();
        let mut piece = [0; 4096];
        loop {
            let read = (&client).read(&mut piece).unwrap();
            if read == 0 {
                break;
            }
            got.extend_from_slice(&piece[..read]);
        }
        serving.join().unwrap();
        assert!(got == answer);
        assert!(pair.held.load(Ordering::Acquire) <= WINDOW);
        wait_until("pipe removed", || {
            pair.near.is_empty() && pair.far.is_empty()
        });
    }

    #[test]
    fn a_server_gone_mid_stream_ends_the_pipe_both_ways() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gone.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let pair = pair();
        let client = connect(&pair, &path);
        let (server, _) = listener.accept().unwrap();
        let writing = {
            let mut client = client.try_clone().unwrap();
            vendetta_instance::spawn(move || {
                let chunk = vec![1; 64 << 10];
                // Ends once the pipe does.
                while client.write_all(&chunk).is_ok() {}
            })
        };
        let mut some = [0; 4096];
        (&server).read_exact(&mut some).unwrap();
        drop(server);
        // Its end shut with the client's bytes unread: an end of file, or a reset.
        match (&client).read_to_end(&mut Vec::new()) {
            Ok(read) => assert_eq!(read, 0),
            Err(error) => assert_eq!(error.kind(), ErrorKind::ConnectionReset),
        }
        writing.join().unwrap();
        wait_until("both ends shut", || {
            pair.near.is_empty() && pair.far.is_empty()
        });
    }
}
