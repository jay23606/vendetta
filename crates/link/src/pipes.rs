//! Byte streams carried over a link: each pipe joins a local socket on one
//! end to one on the other. Either end opens a pipe, numbered in its own
//! range ([`Side`]); the other accepts it. Both ends run the same code: a
//! reader thread copies the local socket into `data` lines while the peer
//! has room, a writer thread copies the peer's `data` into the local socket
//! and acks what it wrote. Each direction holds at most [`WINDOW`] bytes not
//! yet acked, so neither side buffers more, whatever the far socket's reader
//! does. `eof` is a half-close, `shut` an end of both ways.

use crate::Side;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    io::{ErrorKind, Read, Write},
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::{Arc, Condvar, Mutex, OnceLock},
};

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
    resume: Option<ResumeInfo>,
    socket: OnceLock<UnixStream>,
    wake: (UnixStream, UnixStream),
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// Sent to the peer, not acked yet.
    in_flight: usize,
    tx_offset: u64,
    tx_acked: u64,
    unacked: VecDeque<u8>,
    rx_written: u64,
    /// The peer's bytes, not written to the socket yet.
    inbound: VecDeque<Vec<u8>>,
    inbound_bytes: usize,
    got_eof: bool,
    sent_eof: bool,
    wrote_eof: bool,
    shut: bool,
    suspended: bool,
    pending_resume: bool,
    active_threads: usize,
}

struct ThreadGuard<'a> {
    stream: &'a Stream,
}

impl Drop for ThreadGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.stream.state.lock().unwrap();
        state.active_threads = state.active_threads.saturating_sub(1);
        self.stream.changed.notify_all();
    }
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
        let mut next = self.next.lock().unwrap();
        // Fewer than `most` are open, so a free number is near.
        let s = loop {
            let s = self.side.number(*next);
            *next = (*next + 1) % Side::RANGE;
            if !streams.contains_key(&s) {
                break s;
            }
        };
        Self::insert(&mut streams, s, resume)?;
        Ok(s)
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
        Self::insert(&mut streams, s, resume)?;
        Ok(())
    }

    fn wake_pair() -> anyhow::Result<(UnixStream, UnixStream)> {
        let wake = UnixStream::pair()?;
        wake.0.set_nonblocking(true)?;
        wake.1.set_nonblocking(true)?;
        Ok(wake)
    }

    fn insert(
        streams: &mut HashMap<u32, Arc<Stream>>,
        s: u32,
        resume: Option<ResumeInfo>,
    ) -> anyhow::Result<()> {
        let wake = Self::wake_pair()?;
        streams.insert(
            s,
            Arc::new(Stream {
                s,
                resume,
                socket: OnceLock::new(),
                wake,
                state: Mutex::default(),
                changed: Condvar::new(),
            }),
        );
        Ok(())
    }

    /// Registers a previously suspended opener pipe waiting for the peer's resume ack.
    pub fn open_resuming(&self, suspended: SuspendedPipe) -> anyhow::Result<u32> {
        let mut streams = self.streams.lock().unwrap();
        anyhow::ensure!(streams.len() < self.most, "Too many connections");
        let mut next = self.next.lock().unwrap();
        let s = loop {
            let s = self.side.number(*next);
            *next = (*next + 1) % Side::RANGE;
            if !streams.contains_key(&s) {
                break s;
            }
        };
        let wake = Self::wake_pair()?;
        let _ = suspended.socket.set_nonblocking(true);
        let in_flight = suspended.unacked.len();
        let stream = Arc::new(Stream {
            s,
            resume: Some(ResumeInfo {
                id: suspended.id,
                target: suspended.target,
                socket_name: suspended.socket_name,
            }),
            socket: OnceLock::from(suspended.socket),
            wake,
            state: Mutex::new(State {
                in_flight,
                tx_offset: suspended.tx_offset,
                tx_acked: suspended.tx_acked,
                unacked: VecDeque::from(suspended.unacked),
                rx_written: suspended.rx_written,
                inbound: VecDeque::new(),
                inbound_bytes: 0,
                got_eof: suspended.wrote_eof,
                sent_eof: suspended.sent_eof,
                wrote_eof: suspended.wrote_eof,
                shut: false,
                suspended: false,
                pending_resume: true,
                active_threads: 0,
            }),
            changed: Condvar::new(),
        });
        streams.insert(s, stream);
        Ok(s)
    }

    /// Completes resuming an opener pipe once the peer reports `(peer_rx, peer_weof)`.
    pub fn finish_resume_open(self: &Arc<Self>, s: u32, peer_rx: u64, peer_weof: bool) {
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            return;
        };
        let (replay, send_eof, need_read, need_write) = {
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
            let send_eof = state.sent_eof && !peer_weof;
            (replay, send_eof, !state.sent_eof, !state.wrote_eof)
        };
        if !self.send_replay(s, &replay, send_eof, stream.resume.is_some()) {
            return;
        }
        self.spawn_loops(&stream, need_read, need_write);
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
        let wake = Self::wake_pair()?;
        let _ = suspended.socket.set_nonblocking(true);
        let in_flight = suspended.unacked.len();
        let answer = (suspended.rx_written, suspended.wrote_eof);
        let stream = Arc::new(Stream {
            s,
            resume: Some(ResumeInfo {
                id: suspended.id,
                target: suspended.target,
                socket_name: suspended.socket_name,
            }),
            socket: OnceLock::from(suspended.socket),
            wake,
            state: Mutex::new(State {
                in_flight,
                tx_offset: suspended.tx_offset,
                tx_acked: suspended.tx_acked,
                unacked: VecDeque::from(suspended.unacked),
                rx_written: suspended.rx_written,
                inbound: VecDeque::new(),
                inbound_bytes: 0,
                got_eof: suspended.wrote_eof,
                sent_eof: suspended.sent_eof,
                wrote_eof: suspended.wrote_eof,
                shut: false,
                suspended: false,
                pending_resume: false,
                active_threads: 0,
            }),
            changed: Condvar::new(),
        });
        streams.insert(s, stream);
        Ok(answer)
    }

    /// Replays unacked bytes and starts the I/O loops for an accepted resumed pipe.
    pub fn start_resumed_accept(self: &Arc<Self>, s: u32, peer_weof: bool) {
        let Some(stream) = self.streams.lock().unwrap().get(&s).cloned() else {
            return;
        };
        let (replay, send_eof, need_read, need_write) = {
            let state = stream.state.lock().unwrap();
            if state.shut || state.suspended {
                return;
            }
            let replay: Vec<u8> = state.unacked.iter().copied().collect();
            let send_eof = state.sent_eof && !peer_weof;
            (replay, send_eof, !state.sent_eof, !state.wrote_eof)
        };
        if !self.send_replay(s, &replay, send_eof, stream.resume.is_some()) {
            return;
        }
        self.spawn_loops(&stream, need_read, need_write);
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
        let _ = socket.set_nonblocking(true);
        let _ = stream.socket.set(socket);
        {
            let state = stream.state.lock().unwrap();
            if state.shut || state.suspended {
                if let Some(socket) = stream.socket.get() {
                    let _ = socket.shutdown(std::net::Shutdown::Both);
                }
                return;
            }
        }
        self.spawn_loops(&stream, true, true);
    }

    fn spawn_loops(self: &Arc<Self>, stream: &Arc<Stream>, read: bool, write: bool) {
        if !read && !write {
            self.finish(stream);
            return;
        }
        let s = stream.s;
        for reading in [true, false] {
            if (reading && !read) || (!reading && !write) {
                continue;
            }
            {
                let mut state = stream.state.lock().unwrap();
                if state.shut || state.suspended {
                    return;
                }
                state.active_threads += 1;
            }
            let (pipes, thread_stream) = (self.clone(), stream.clone());
            let spawned = vendetta_instance::Builder::new()
                .name(format!("pipe {s}"))
                .spawn(move || {
                    let _guard = ThreadGuard {
                        stream: &thread_stream,
                    };
                    if reading {
                        pipes.read_loop(&thread_stream);
                    } else {
                        pipes.write_loop(&thread_stream);
                    }
                });
            if spawned.is_err() {
                {
                    let mut state = stream.state.lock().unwrap();
                    state.active_threads = state.active_threads.saturating_sub(1);
                    stream.changed.notify_all();
                }
                self.shut(s, Some("Could not start the pipe".into()), true);
                return;
            }
        }
    }

    /// Ends pipe `s` both ways, telling the peer when `tell`.
    pub fn shut(&self, s: u32, error: Option<String>, tell: bool) {
        let Some(stream) = self.streams.lock().unwrap().remove(&s) else {
            return;
        };
        stream.state.lock().unwrap().shut = true;
        let _ = (&stream.wake.1).write(&[1]);
        stream.changed.notify_all();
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
    /// returning the resumable ones once their I/O threads have stopped.
    pub fn suspend_all(&self) -> Vec<SuspendedPipe> {
        let streams: Vec<Arc<Stream>> = self
            .streams
            .lock()
            .unwrap()
            .drain()
            .map(|(_, stream)| stream)
            .collect();
        for stream in &streams {
            stream.state.lock().unwrap().suspended = true;
            let _ = (&stream.wake.1).write(&[1]);
            stream.changed.notify_all();
        }
        let mut suspended = Vec::new();
        for stream in streams {
            let mut state = stream.state.lock().unwrap();
            while state.active_threads > 0 {
                state = stream.changed.wait(state).unwrap();
            }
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
        match pipe {
            Pipe::Data { data, .. } => {
                let bytes = STANDARD.decode(data.as_bytes());
                let mut state = stream.state.lock().unwrap();
                match bytes {
                    Ok(bytes) if !state.got_eof && state.inbound_bytes + bytes.len() <= WINDOW => {
                        state.inbound_bytes += bytes.len();
                        state.inbound.push_back(bytes);
                    }
                    _ => {
                        drop(state);
                        self.shut(s, Some("The pipe's peer broke its window".into()), true);
                        return;
                    }
                }
            }
            Pipe::Ack { n, .. } => {
                let mut state = stream.state.lock().unwrap();
                let ack = usize::try_from(n)
                    .unwrap_or(usize::MAX)
                    .min(state.in_flight);
                state.tx_acked += ack as u64;
                state.unacked.drain(..ack);
                state.in_flight = state.unacked.len();
            }
            Pipe::Eof { .. } => stream.state.lock().unwrap().got_eof = true,
            Pipe::Shut { .. } => {
                self.shut(s, None, false);
                return;
            }
        }
        stream.changed.notify_all();
    }

    /// Removes a pipe both of whose directions ended.
    fn finish(&self, stream: &Stream) {
        let done = {
            let state = stream.state.lock().unwrap();
            state.sent_eof && state.wrote_eof && !state.shut && !state.suspended
        };
        if done {
            let mut streams = self.streams.lock().unwrap();
            if streams
                .get(&stream.s)
                .is_some_and(|open| std::ptr::eq(open.as_ref(), stream))
            {
                streams.remove(&stream.s);
            }
        }
    }

    fn poll_socket(fd: std::os::fd::RawFd, wake: std::os::fd::RawFd, events: i16) -> bool {
        let mut fds = [
            libc::pollfd {
                fd,
                events,
                revents: 0,
            },
            libc::pollfd {
                fd: wake,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: two valid pollfds.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        fds[1].revents & libc::POLLIN != 0
    }

    fn read_loop(&self, stream: &Stream) {
        let s = stream.s;
        let mut socket = stream.socket.get().expect("a started pipe's socket");
        let sock_fd = socket.as_raw_fd();
        let wake_fd = stream.wake.0.as_raw_fd();
        let mut buffer = vec![0; CHUNK];
        loop {
            let room = {
                let mut state = stream.state.lock().unwrap();
                while state.in_flight >= WINDOW && !state.shut && !state.suspended {
                    state = stream.changed.wait(state).unwrap();
                }
                if state.shut || state.suspended || state.sent_eof {
                    return;
                }
                WINDOW - state.in_flight
            };
            let read = match socket.read(&mut buffer[..room.min(CHUNK)]) {
                Ok(read) => read,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if Self::poll_socket(sock_fd, wake_fd, libc::POLLIN) {
                        let state = stream.state.lock().unwrap();
                        if state.shut || state.suspended {
                            return;
                        }
                    }
                    continue;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.shut(s, Some(error.to_string()), true);
                    return;
                }
            };
            if read == 0 {
                let suspended = {
                    let mut state = stream.state.lock().unwrap();
                    if state.shut || state.suspended {
                        return;
                    }
                    state.sent_eof = true;
                    false
                };
                if !suspended && !(self.send)(Pipe::Eof { s }) {
                    if stream.resume.is_none() {
                        self.shut(s, None, false);
                    }
                    return;
                }
                self.finish(stream);
                return;
            }
            let suspended = {
                let mut state = stream.state.lock().unwrap();
                if state.shut {
                    return;
                }
                state.tx_offset += read as u64;
                state.unacked.extend(&buffer[..read]);
                state.in_flight = state.unacked.len();
                state.suspended
            };
            if suspended {
                return;
            }
            let data = STANDARD.encode(&buffer[..read]);
            if !(self.send)(Pipe::Data { s, data }) {
                let state = stream.state.lock().unwrap();
                if state.suspended || stream.resume.is_some() {
                    return;
                }
                drop(state);
                self.shut(s, None, false);
                return;
            }
        }
    }

    fn write_loop(&self, stream: &Stream) {
        let s = stream.s;
        let mut socket = stream.socket.get().expect("a started pipe's socket");
        let sock_fd = socket.as_raw_fd();
        let wake_fd = stream.wake.0.as_raw_fd();
        loop {
            let chunk = {
                let mut state = stream.state.lock().unwrap();
                loop {
                    if state.shut || state.suspended {
                        return;
                    }
                    if let Some(chunk) = state.inbound.pop_front() {
                        state.inbound_bytes -= chunk.len();
                        break Some(chunk);
                    }
                    if state.got_eof {
                        break None;
                    }
                    state = stream.changed.wait(state).unwrap();
                }
            };
            let Some(chunk) = chunk else {
                let _ = socket.shutdown(std::net::Shutdown::Write);
                stream.state.lock().unwrap().wrote_eof = true;
                self.finish(stream);
                return;
            };
            let mut pos = 0;
            while pos < chunk.len() {
                match socket.write(&chunk[pos..]) {
                    Ok(0) => {
                        self.shut(s, Some("Write zero".into()), true);
                        return;
                    }
                    Ok(written) => {
                        pos += written;
                        stream.state.lock().unwrap().rx_written += written as u64;
                    }
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        if Self::poll_socket(sock_fd, wake_fd, libc::POLLOUT) {
                            let state = stream.state.lock().unwrap();
                            if state.shut || state.suspended {
                                return;
                            }
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) => {
                        self.shut(s, Some(error.to_string()), true);
                        return;
                    }
                }
            }
            if stream.state.lock().unwrap().suspended {
                return;
            }
            if !(self.send)(Pipe::Ack {
                s,
                n: chunk.len() as u64,
            }) {
                if stream.state.lock().unwrap().suspended || stream.resume.is_some() {
                    return;
                }
                self.shut(s, None, false);
                return;
            }
        }
    }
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
}
