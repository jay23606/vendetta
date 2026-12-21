//! One worker ↔ coordinator link, as either end runs it, over
//! `crates/link`'s envelope: channels this end opens to call the other
//! (`lease`), channels the other opens into this end, each served by a local
//! stream of control frames (`accept`), events on channel 0 both ways, and
//! pipes, each a connection to one of the coordinator's proxies
//! (`proxies.rs`), windowed as `vendetta_link::pipes` carries them.
//! One thread owns the WebSocket ([`drive`]); everything else queues lines.

mod forward;
pub mod wire;

use crate::park::{self, Park, Pool};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufReader, ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket};
use vendetta_link::{Channels, EVENTS, Pipe, Pipes, Side, pipes::SuspendedPipe};
use vendetta_protocol::{Event, Frame};
use vendetta_protocol_rt::Uncertain;
use wire::{Line, Own};

/// Lines queued for the peer at most; past it, the link closes.
const QUEUED: usize = 4096;
/// Bytes queued for the peer at most, as lines run up to
/// [`vendetta_link::MAX_LINE`]: a few of the largest fit, and a peer slow to
/// read costs this end no more memory than this before the link closes.
const QUEUED_BYTES: usize = 128 * 1024 * 1024;
/// A channel's local reader that takes nothing this long loses the channel:
/// the link's one thread writes to it, and never waits longer on one.
const LOCAL_WRITE: Duration = Duration::from_secs(5);
/// Connections to the coordinator's proxies open at once on one link: as
/// many as a worker's target takes of both (`plugins/claude-proxy`).
pub(crate) const PIPES: usize = 192;

enum Reply {
    Done(Value),
    Refused(String),
    Uncertain(String),
}

/// Opens a local stream for a channel the peer opened: control frames in
/// and out, as a connection to a control socket carries.
pub type Accept = Box<dyn Fn() -> Result<UnixStream> + Send + Sync>;
/// An event from the peer, on channel 0.
pub(crate) type OnEvent = Box<dyn Fn(Event) + Send + Sync>;

/// The lines a link queued for its peer, in order, as [`drive`] takes them.
pub struct Lines {
    lines: Receiver<Vec<u8>>,
    queued: Arc<AtomicUsize>,
}

impl Lines {
    fn taken(&self, line: Vec<u8>) -> Vec<u8> {
        self.queued.fetch_sub(line.len(), Ordering::AcqRel);
        line
    }

    pub fn try_recv(&self) -> Option<Vec<u8>> {
        self.lines.try_recv().ok().map(|line| self.taken(line))
    }

    /// The next line, waiting for one; none once the link is gone.
    #[cfg(test)]
    pub fn recv(&self) -> Option<Vec<u8>> {
        self.lines.recv().ok().map(|line| self.taken(line))
    }
}

pub struct Link {
    out: SyncSender<Vec<u8>>,
    /// Bytes of the lines in `out`, bounded by `bound`.
    queued: Arc<AtomicUsize>,
    bound: usize,
    channels: Channels,
    pending: Mutex<HashMap<(u32, u64), SyncSender<Reply>>>,
    next_id: AtomicU64,
    closed: AtomicBool,
    suspending: AtomicBool,
    resumable_pipes: AtomicBool,
    /// The peer's channels into this end: the local stream serving each.
    served: Mutex<HashMap<u32, UnixStream>>,
    /// Channels this end opened as streams ([`Link::open_stream`]): the far
    /// end of each, with its generation, as a number is used again.
    streams: Mutex<HashMap<u32, (u64, UnixStream)>>,
    generation: AtomicU64,
    accept: Accept,
    on_event: OnEvent,
    seq: AtomicU64,
    /// Connections to the coordinator's proxies, the worker's end opening them.
    pipes: Arc<Pipes>,
    /// Written whenever a line is queued, so [`drive`] sends it at once
    /// rather than at its next look up from the socket.
    wake: (UnixStream, UnixStream),
    /// The local streams of its channels, read by one thread.
    forwards: Arc<forward::Forwards>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.forwards.poke();
    }
}

impl Link {
    pub fn new(side: Side, accept: Accept, on_event: OnEvent) -> (Arc<Self>, Lines) {
        Self::bounded(side, accept, on_event, QUEUED_BYTES)
    }

    fn bounded(side: Side, accept: Accept, on_event: OnEvent, bound: usize) -> (Arc<Self>, Lines) {
        let (out, lines) = mpsc::sync_channel(QUEUED);
        let queued = Arc::new(AtomicUsize::new(0));
        let wake = UnixStream::pair().expect("a socket pair");
        for end in [&wake.0, &wake.1] {
            end.set_nonblocking(true).expect("a nonblocking socket");
        }
        (
            Arc::new_cyclic(|this: &std::sync::Weak<Self>| Self {
                out,
                queued: queued.clone(),
                bound,
                channels: Channels::new(side),
                pending: Mutex::default(),
                next_id: AtomicU64::new(1),
                closed: AtomicBool::new(false),
                suspending: AtomicBool::new(false),
                resumable_pipes: AtomicBool::new(true),
                served: Mutex::default(),
                streams: Mutex::default(),
                generation: AtomicU64::new(0),
                accept,
                on_event,
                seq: AtomicU64::new(0),
                pipes: {
                    let this = this.clone();
                    Pipes::with_most(
                        side,
                        Box::new(move |pipe| {
                            this.upgrade()
                                .is_some_and(|link| link.send(&Line::Pipe(pipe)).is_ok())
                        }),
                        PIPES,
                    )
                },
                wake,
                forwards: Arc::new(forward::Forwards::new().expect("a link's channel reader")),
            }),
            Lines { lines, queued },
        )
    }

    pub fn set_resumable_pipes(&self, resumable: bool) {
        self.resumable_pipes.store(resumable, Ordering::Release);
    }

    pub fn resumable_pipes(&self) -> bool {
        self.resumable_pipes.load(Ordering::Acquire)
    }

    /// Readable whenever a line is queued, until the next [`Driver::pass`].
    pub fn wake_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        std::os::fd::AsFd::as_fd(&self.wake.0)
    }

    /// Lines are queued for the peer.
    pub fn has_queued(&self) -> bool {
        self.queued.load(Ordering::Acquire) > 0
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.suspending.load(Ordering::Acquire)
    }

    fn send_bytes(&self, line: Vec<u8>) -> Result<()> {
        ensure!(!self.closed(), "coordinator_unreachable: the link is down");
        let size = line.len();
        let queued = self.queued.fetch_add(size, Ordering::AcqRel) + size;
        if queued > self.bound || self.out.try_send(line).is_err() {
            self.queued.fetch_sub(size, Ordering::AcqRel);
            if self.resumable_pipes() {
                self.request_suspend();
            } else {
                self.close();
            }
            bail!("coordinator_unreachable: the link stopped reading");
        }
        // Full, it is awake already.
        let _ = (&self.wake.1).write(&[0]);
        Ok(())
    }

    pub fn send(&self, line: &Line) -> Result<()> {
        self.send_bytes(line.to_vec()?)
    }

    fn send_frame(&self, c: u32, frame: &Frame) -> Result<()> {
        self.send_bytes(vendetta_link::frame_line(c, &serde_json::to_vec(frame)?))
    }

    /// Tells the peer of an event, on channel 0.
    pub fn event(&self, event: &Event) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.send_frame(
            EVENTS,
            &Frame::Event {
                seq,
                event: event.clone(),
            },
        );
    }

    /// Ends the link: every waiting call is uncertain, every served channel shut.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        self.close_channels();
        self.pipes.shut_all();
    }

    /// Signals [`drive_suspending`] to wake and exit for handover/relink.
    pub fn request_suspend(&self) {
        self.suspending.store(true, Ordering::Release);
        let _ = (&self.wake.1).write(&[0]);
    }

    /// Suspends the link for handover/relink: closes channels and pending
    /// calls as [`Self::close`], but suspends resumable pipes without shutting
    /// their local sockets.
    pub fn suspend(&self) -> Vec<SuspendedPipe> {
        if !self.resumable_pipes() {
            self.close();
            return Vec::new();
        }
        if self.closed.swap(true, Ordering::AcqRel) {
            return Vec::new();
        }
        self.close_channels();
        self.pipes.suspend_all()
    }

    fn close_channels(&self) {
        for (_, waiter) in self.pending.lock().unwrap().drain() {
            let _ = waiter.try_send(Reply::Uncertain("The coordinator's link ended".into()));
        }
        for (_, stream) in self.served.lock().unwrap().drain() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        for (_, (_, stream)) in self.streams.lock().unwrap().drain() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        self.channels.clear();
    }

    /// Carries `stream`, a local connection, to the peer's `socket` of
    /// proxy target `target`: a pipe of this end's, which the peer joins to
    /// its socket of that name or shuts. Refused, the stream ends.
    pub fn open_pipe(&self, target: &str, socket: &str, stream: UnixStream) -> Result<()> {
        self.try_open_pipe(target, socket, stream)
            .map_err(|(_, error)| error)
    }

    /// Like [`Self::open_pipe`], returning `stream` if the link could not send
    /// the connect line so the caller can wait for a relink and retry.
    pub fn try_open_pipe(
        &self,
        target: &str,
        socket: &str,
        stream: UnixStream,
    ) -> std::result::Result<(), (UnixStream, anyhow::Error)> {
        let opened = if self.resumable_pipes() {
            vendetta_protocol_rt::process::uuid().and_then(|id| {
                let s =
                    self.pipes
                        .open_resumable(id.clone(), target.to_owned(), socket.to_owned())?;
                Ok((s, Some(id)))
            })
        } else {
            self.pipes.open().map(|s| (s, None))
        };
        let (s, id) = match opened {
            Ok(pair) => pair,
            Err(error) => return Err((stream, error)),
        };
        let told = self.send(&Line::Other(Own::Connect {
            s,
            target: target.to_owned(),
            socket: socket.to_owned(),
            id,
        }));
        if let Err(error) = told {
            self.pipes.shut(s, None, false);
            return Err((stream, error));
        }
        self.pipes.start(s, stream);
        Ok(())
    }

    /// Resumes previously suspended opener pipes over this new link.
    pub fn resume_pipes(&self, pipes: Vec<SuspendedPipe>) {
        for pipe in pipes {
            let id = pipe.id.clone();
            let rx_written = pipe.rx_written;
            let wrote_eof = pipe.wrote_eof;
            let Ok(s) = self.pipes.open_resuming(pipe) else {
                continue;
            };
            if self
                .send(&Line::Other(Own::ResumePipe {
                    s,
                    id,
                    rx_written,
                    wrote_eof,
                }))
                .is_err()
            {
                self.pipes.shut(s, None, false);
            }
        }
    }

    /// Completes resuming an opener pipe once the peer answers [`Own::ResumedPipe`].
    pub fn finish_resume_open(&self, s: u32, rx_written: u64, wrote_eof: bool) {
        self.pipes.finish_resume_open(s, rx_written, wrote_eof);
    }

    /// Resumes an accepted pipe from a previous link session.
    pub fn resume_accepted(&self, s: u32, suspended: SuspendedPipe, peer_rx: u64, peer_weof: bool) {
        match self.pipes.resume_accept(s, suspended, peer_rx, peer_weof) {
            Ok((rx_written, wrote_eof)) => {
                if self
                    .send(&Line::Other(Own::ResumedPipe {
                        s,
                        rx_written,
                        wrote_eof,
                    }))
                    .is_err()
                {
                    self.pipes.shut(s, None, false);
                    return;
                }
                self.pipes.start_resumed_accept(s, peer_weof);
            }
            Err(error) => self.refuse_pipe(s, &format!("{error:#}")),
        }
    }

    /// The peer's pipe `s`, joined to the local socket at `path`; none, or
    /// one that does not answer, shuts it with the reason.
    pub fn join_pipe(self: &Arc<Self>, s: u32, path: Option<PathBuf>) {
        self.join_pipe_resumable(s, None, "", "", path);
    }

    /// Like [`Self::join_pipe`], tagging the pipe with `id` when present so it
    /// can survive link or process restarts.
    pub fn join_pipe_resumable(
        self: &Arc<Self>,
        s: u32,
        id: Option<String>,
        target: &str,
        socket: &str,
        path: Option<PathBuf>,
    ) {
        let refuse = |error: String| {
            let _ = self.send(&Line::Pipe(Pipe::Shut {
                s,
                error: Some(error),
            }));
        };
        let Some(path) = path else {
            return refuse("No such socket".into());
        };
        let accepted = match id.filter(|_| self.resumable_pipes()) {
            Some(id) => self
                .pipes
                .accept_resumable(s, id, target.to_owned(), socket.to_owned()),
            None => self.pipes.accept(s),
        };
        if let Err(error) = accepted {
            return refuse(format!("{error:#}"));
        }
        self.pipes.join(s, path, Vec::new());
    }

    /// The peer's pipe `s`, accepted at once, then joined to the local
    /// socket at `path` once `header` is written to it: what the socket's
    /// server reads first is this side's.
    pub fn join_pipe_with(self: &Arc<Self>, s: u32, path: PathBuf, header: Vec<u8>) {
        if let Err(error) = self.pipes.accept(s) {
            return self.refuse_pipe(s, &format!("{error:#}"));
        }
        self.pipes.join(s, path, header);
    }

    /// The peer's pipe `s`, joined to `stream`, a local end this side made.
    pub fn join_stream(self: &Arc<Self>, s: u32, stream: UnixStream) {
        if let Err(error) = self.pipes.accept(s) {
            self.refuse_pipe(s, &format!("{error:#}"));
            return;
        }
        self.pipes.start(s, stream);
    }

    /// Shuts the peer's pipe `s` with `error`, never joined.
    pub fn refuse_pipe(&self, s: u32, error: &str) {
        let _ = self.send(&Line::Pipe(Pipe::Shut {
            s,
            error: Some(error.to_owned()),
        }));
    }

    /// Pipes open now, either end's.
    #[cfg(test)]
    pub fn pipes(&self) -> usize {
        self.pipes.len()
    }

    fn fail_channel(&self, c: u32, error: &str) {
        let mut pending = self.pending.lock().unwrap();
        let keys: Vec<_> = pending
            .keys()
            .filter(|(channel, _)| *channel == c)
            .copied()
            .collect();
        for key in keys {
            if let Some(waiter) = pending.remove(&key) {
                let _ = waiter.try_send(Reply::Uncertain(error.to_owned()));
            }
        }
    }

    fn request(&self, c: u32, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::sync_channel(1);
        self.pending.lock().unwrap().insert((c, id), sender);
        let frame = Frame::Request {
            id,
            method: method.into(),
            params,
        };
        if let Err(error) = self.send_frame(c, &frame) {
            self.pending.lock().unwrap().remove(&(c, id));
            return Err(error);
        }
        match receiver.recv_timeout(timeout) {
            Ok(Reply::Done(value)) => Ok(value),
            Ok(Reply::Refused(error)) => Err(anyhow!(error)),
            Ok(Reply::Uncertain(error)) => Err(Uncertain(error).into()),
            Err(_) => {
                self.pending.lock().unwrap().remove(&(c, id));
                Err(Uncertain("The other side did not answer in time".into()).into())
            }
        }
    }

    /// A channel of this end's, said hello on, for a sequence of calls.
    pub fn lease(self: &Arc<Self>) -> Result<Lease> {
        self.lease_for_caller(false)
    }

    /// A channel of this end's, said hello on, noting whether the caller is
    /// an owner worker.
    pub fn lease_for_caller(self: &Arc<Self>, owner_caller: bool) -> Result<Lease> {
        let c = self
            .channels
            .allocate()
            .context("coordinator_busy: every channel of the link is in use; try again")?;
        let lease = Lease {
            link: self.clone(),
            c,
        };
        self.send(&Line::Open { c })?;
        let hello = if owner_caller {
            json!({
                "plugin": "coordinator-link",
                "protocol": vendetta_protocol::PROTOCOL,
                "owner_caller": true,
            })
        } else {
            json!({"plugin": "coordinator-link", "protocol": vendetta_protocol::PROTOCOL})
        };
        self.request(c, "hello", hello, Duration::from_secs(10))
            .map_err(|error| anyhow!("{error:#}"))?;
        Ok(lease)
    }

    /// A channel of this end's as a local stream of control frames: what is
    /// written to it goes to the peer, what the peer sends comes out of it,
    /// events included. Closing the stream closes the channel; the channel's
    /// or the link's end shuts the stream.
    pub fn open_stream(self: &Arc<Self>) -> Result<UnixStream> {
        let c = self
            .channels
            .allocate()
            .context("coordinator_busy: every channel of the link is in use; try again")?;
        let (near, far) = UnixStream::pair()?;
        far.set_write_timeout(Some(LOCAL_WRITE))?;
        let reader = far.try_clone()?;
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        self.streams.lock().unwrap().insert(c, (generation, far));
        if let Err(error) = self.send(&Line::Open { c }) {
            self.streams.lock().unwrap().remove(&c);
            self.channels.reuse(c);
            return Err(error);
        }
        if let Err(error) = self
            .forwards
            .add(self, forward::Kind::Opened { c, generation }, reader)
        {
            self.streams.lock().unwrap().remove(&c);
            let _ = self.send(&Line::Close { c });
            return Err(error.into());
        }
        Ok(near)
    }

    /// One line from the peer; the link's own lines go back to the caller.
    pub fn received(self: &Arc<Self>, line: Line) -> Result<Option<Own>> {
        match line {
            Line::Other(own) => return Ok(Some(own)),
            Line::Open { c } => {
                if let Err(error) = self.open_served(c) {
                    self.send(&Line::Closed {
                        c,
                        error: Some(format!("{error:#}")),
                    })?;
                }
            }
            Line::Frame { c, frame } => {
                let stream = self
                    .streams
                    .lock()
                    .unwrap()
                    .get(&c)
                    .and_then(|(_, stream)| stream.try_clone().ok());
                if let Some(mut stream) = stream {
                    let written = stream
                        .write_all(frame.get().as_bytes())
                        .and_then(|()| stream.write_all(b"\n"));
                    if written.is_err()
                        && let Some((_, stream)) = self.streams.lock().unwrap().remove(&c)
                    {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                        self.send(&Line::Close { c })?;
                    }
                } else if self.channels.ours(c) && c != EVENTS {
                    let frame: Frame =
                        serde_json::from_str(frame.get()).context("Invalid frame")?;
                    if let Frame::Response { id, result, error } = frame
                        && let Some(waiter) = self.pending.lock().unwrap().remove(&(c, id))
                    {
                        let _ = waiter.try_send(match (result, error) {
                            (_, Some(error)) => Reply::Refused(error),
                            (result, None) => Reply::Done(result.unwrap_or(Value::Null)),
                        });
                    }
                } else if c == EVENTS {
                    if let Ok(Frame::Event { event, .. }) = serde_json::from_str(frame.get()) {
                        (self.on_event)(event);
                    }
                } else {
                    self.write_served(c, frame.get().as_bytes());
                }
            }
            Line::Close { c } => {
                if let Some(stream) = self.served.lock().unwrap().remove(&c) {
                    // Its reader sees the end and says it closed.
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
            }
            Line::Closed { c, error } => {
                if let Some((_, stream)) = self.streams.lock().unwrap().remove(&c) {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
                self.fail_channel(c, error.as_deref().unwrap_or("Channel closed"));
                self.channels.reuse(c);
            }
            Line::Pipe(Pipe::Shut { s, error }) => {
                if self.resumable_pipes()
                    && let Some((id, target, socket)) = self.pipes.reopen_pending_resume(s)
                {
                    if self
                        .send(&Line::Other(Own::Connect {
                            s,
                            target,
                            socket,
                            id: Some(id),
                        }))
                        .is_ok()
                    {
                        self.pipes.finish_resume_open(s, 0, false);
                    } else {
                        self.pipes.shut(s, error, false);
                    }
                } else {
                    self.pipes.receive(Pipe::Shut { s, error });
                }
            }
            Line::Pipe(pipe) => self.pipes.receive(pipe),
        }
        Ok(None)
    }

    fn open_served(self: &Arc<Self>, c: u32) -> Result<()> {
        let mut served = self.served.lock().unwrap();
        self.channels.accept(c)?;
        let stream = match (self.accept)() {
            Ok(stream) => stream,
            Err(error) => {
                self.channels.ended(c);
                return Err(error);
            }
        };
        // A local reader that stops reading loses its channel, never the link.
        stream.set_write_timeout(Some(LOCAL_WRITE))?;
        let reader = stream.try_clone()?;
        served.insert(c, stream);
        if let Err(error) = self.forwards.add(self, forward::Kind::Served { c }, reader) {
            served.remove(&c);
            self.channels.ended(c);
            return Err(error.into());
        }
        Ok(())
    }

    fn write_served(&self, c: u32, frame: &[u8]) {
        let stream = self
            .served
            .lock()
            .unwrap()
            .get(&c)
            .and_then(|stream| stream.try_clone().ok());
        let written = stream.context("No such channel").and_then(|mut stream| {
            ensure!(
                frame.len() < vendetta_protocol::MAX_FRAME,
                "Control frame is too large"
            );
            stream.write_all(frame)?;
            stream.write_all(b"\n")?;
            Ok(())
        });
        if written.is_err()
            && let Some(stream) = self.served.lock().unwrap().remove(&c)
        {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// A channel this end opened; closed when dropped.
pub struct Lease {
    link: Arc<Link>,
    c: u32,
}

impl Lease {
    pub fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        self.link.request(self.c, method, params, timeout)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.link.send(&Line::Close { c: self.c });
        self.link.fail_channel(self.c, "Channel closed");
    }
}

/// Whether a socket operation only has to wait: its timeout passed.
fn waits(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

/// Runs a link on `socket` until it ends: queued lines out, the peer's in,
/// pings both ways. `own` takes the link's own lines; `tick` runs between
/// reads and ends the link when it returns false. Between reads the loop
/// waits on `fd`, the socket's descriptor, and on a line being queued, at
/// most `idle`, which is how often `tick` runs while nothing comes. The
/// socket's read and write timeouts must be short: a read is tried once
/// `fd` is readable or right after one that read a message.
/// A write the peer is not reading yet waits in the socket's buffer while
/// this end goes on reading, so two ends with much to send never wait on
/// each other; the link ends only when the peer reads nothing for
/// [`vendetta_link::WRITE_DEADLINE`].
pub fn drive<S: Read + Write>(
    socket: &mut WebSocket<S>,
    fd: std::os::fd::RawFd,
    idle: Duration,
    link: &Arc<Link>,
    lines: &Lines,
    own: impl FnMut(Own) -> Result<()>,
    tick: impl FnMut() -> Result<bool>,
) -> Result<()> {
    let (result, _) = drive_inner(socket, fd, idle, link, lines, own, tick, false);
    result
}

/// Like [`drive`], but suspends resumable pipes instead of shutting them when
/// the link ends or [`Link::request_suspend`] is called.
pub fn drive_suspending<S: Read + Write>(
    socket: &mut WebSocket<S>,
    fd: std::os::fd::RawFd,
    idle: Duration,
    link: &Arc<Link>,
    lines: &Lines,
    own: impl FnMut(Own) -> Result<()>,
    tick: impl FnMut() -> Result<bool>,
) -> (Result<()>, Vec<SuspendedPipe>) {
    drive_inner(socket, fd, idle, link, lines, own, tick, true)
}

#[allow(clippy::too_many_arguments)]
fn drive_inner<S: Read + Write>(
    socket: &mut WebSocket<S>,
    fd: std::os::fd::RawFd,
    idle: Duration,
    link: &Arc<Link>,
    lines: &Lines,
    mut own: impl FnMut(Own) -> Result<()>,
    mut tick: impl FnMut() -> Result<bool>,
    suspend_pipes: bool,
) -> (Result<()>, Vec<SuspendedPipe>) {
    use std::os::fd::AsRawFd;
    let idle_ms = i32::try_from(idle.as_millis()).unwrap_or(i32::MAX);
    let mut driver = Driver::new();
    // A first pass reads at once: the peer may have spoken already.
    let mut readable = true;
    let result = loop {
        let write = match driver.pass(socket, link, lines, readable, &mut own, &mut tick) {
            Err(error) => break Err(error),
            Ok(Pass::Ended) => break Ok(()),
            Ok(Pass::Busy) => {
                readable = true;
                continue;
            }
            Ok(Pass::Wait { write }) => write,
        };
        // Wait for the peer, a line queued, or room to write once stalled.
        let mut fds = [
            libc::pollfd {
                fd,
                events: libc::POLLIN | if write { libc::POLLOUT } else { 0 },
                revents: 0,
            },
            libc::pollfd {
                fd: link.wake.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let queued = !write && link.queued.load(Ordering::Acquire) > 0;
        // SAFETY: two valid pollfds, for the length given.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, if queued { 0 } else { idle_ms }) };
        readable = fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0;
    };
    let suspended = if suspend_pipes {
        link.suspend()
    } else {
        link.close();
        Vec::new()
    };
    (result, suspended)
}

/// What a pass of a link left it waiting on.
pub enum Pass {
    /// The link ended, its peer closing it or `tick` ending it.
    Ended,
    /// It read a message: more may be buffered past the socket, so the next
    /// pass reads without waiting.
    Busy,
    /// For the socket to be readable, or writable when `write` (its peer
    /// has not read what is queued), a line to be queued, or the next tick.
    Wait { write: bool },
}

/// A link's loop between passes, which [`drive`] runs on its own thread
/// and a poller can run a pass at a time ([`Self::pass`]), waking on the
/// socket's descriptor and [`Link::wake_fd`].
pub struct Driver {
    silence: Duration,
    heard: Instant,
    pinged: Instant,
    /// Since when queued bytes have waited for the peer to read them.
    stalled: Option<Instant>,
}

impl Default for Driver {
    fn default() -> Self {
        Self::new()
    }
}

impl Driver {
    pub fn new() -> Self {
        Self {
            silence: wire::silence(),
            heard: Instant::now(),
            pinged: Instant::now(),
            stalled: None,
        }
    }

    /// One pass: queued lines out, at most one message in when `readable`,
    /// a ping when one is due, then `tick`. The socket's read and write
    /// timeouts must be short: a read is tried only when `readable`.
    /// A write the peer is not reading yet waits in the socket's buffer while
    /// this end goes on reading, so two ends with much to send never wait on
    /// each other; the link ends only when the peer reads nothing for
    /// [`vendetta_link::WRITE_DEADLINE`].
    pub fn pass<S: Read + Write>(
        &mut self,
        socket: &mut WebSocket<S>,
        link: &Arc<Link>,
        lines: &Lines,
        readable: bool,
        own: &mut impl FnMut(Own) -> Result<()>,
        tick: &mut impl FnMut() -> Result<bool>,
    ) -> Result<Pass> {
        // Every wake is for lines this pass takes.
        while (&link.wake.0)
            .read(&mut [0; 256])
            .is_ok_and(|read| read > 0)
        {}
        if link.suspending.load(Ordering::Acquire) {
            if self.stalled.is_none() {
                while let Some(line) = lines.try_recv() {
                    if socket
                        .write(Message::text(String::from_utf8(line)?))
                        .is_err()
                    {
                        break;
                    }
                }
                let _ = socket.flush();
            }
            return Ok(Pass::Ended);
        }
        ensure!(!link.closed(), "The link was closed");
        self.write(socket, lines)?;
        let mut busy = false;
        if readable {
            match socket.read() {
                Ok(Message::Text(text)) => {
                    self.heard = Instant::now();
                    busy = true;
                    let line = Line::parse(text.as_bytes()).context("Invalid link line")?;
                    match link.received(line)? {
                        Some(Own::Ping) => link.send(&Line::Other(Own::Pong))?,
                        Some(Own::Pong) => {}
                        Some(other) => own(other)?,
                        None => {}
                    }
                }
                Ok(Message::Close(_)) => return Ok(Pass::Ended),
                Ok(_) => {
                    self.heard = Instant::now();
                    busy = true;
                }
                Err(tungstenite::Error::Io(error)) if waits(&error) => {}
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                    return Ok(Pass::Ended);
                }
                Err(error) => return Err(error.into()),
            }
        }
        ensure!(
            self.heard.elapsed() < self.silence,
            "The other side went silent"
        );
        if self.pinged.elapsed() >= wire::ping_every() {
            self.pinged = Instant::now();
            link.send(&Line::Other(Own::Ping))?;
        }
        if !tick()? {
            return Ok(Pass::Ended);
        }
        Ok(if busy {
            Pass::Busy
        } else {
            Pass::Wait {
                write: self.stalled.is_some(),
            }
        })
    }

    /// Lines queued for the peer, without reading: what a pass does first,
    /// and all a turn does that only has lines to send. Whether the socket
    /// waits for its peer to read ([`Pass::Wait`]'s `write`); none when the
    /// link is ending, for [`Self::pass`] to end it.
    pub fn send<S: Read + Write>(
        &mut self,
        socket: &mut WebSocket<S>,
        link: &Arc<Link>,
        lines: &Lines,
    ) -> Result<Option<bool>> {
        if link.closed() {
            return Ok(None);
        }
        while (&link.wake.0)
            .read(&mut [0; 256])
            .is_ok_and(|read| read > 0)
        {}
        self.write(socket, lines)?;
        Ok(Some(self.stalled.is_some()))
    }

    fn write<S: Read + Write>(&mut self, socket: &mut WebSocket<S>, lines: &Lines) -> Result<()> {
        // Queue more only while the socket takes what is queued: a
        // peer slow to read holds its lines here, where the queue's
        // bound applies, never blocking this loop's reads.
        if self.stalled.is_none() {
            while let Some(line) = lines.try_recv() {
                match socket.write(Message::text(String::from_utf8(line)?)) {
                    Ok(()) => {}
                    Err(tungstenite::Error::Io(error)) if waits(&error) => {
                        // Kept in the socket's buffer, sent by a later flush.
                        self.stalled.get_or_insert_with(Instant::now);
                        break;
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        }
        match socket.flush() {
            Ok(()) => self.stalled = None,
            Err(tungstenite::Error::Io(error)) if waits(&error) => {
                self.stalled.get_or_insert_with(Instant::now);
            }
            Err(error) => return Err(error.into()),
        }
        ensure!(
            self.stalled
                .is_none_or(|since| since.elapsed() < vendetta_link::WRITE_DEADLINE),
            "The other side read nothing for {} s",
            vendetta_link::WRITE_DEADLINE.as_secs()
        );
        Ok(())
    }
}

/// What answers a channel's requests in-process: a method and its params.
pub type Handler = dyn Fn(&str, Value) -> Result<Value> + Send + Sync;

/// Channels the peer opened that this end answers in-process, as a control
/// socket would: each the far end of what [`Accept`] returns. A channel
/// waits for its next request in one poller, holding no thread; a thread of
/// the `read` pool reads it and answers `hello`, and each other request is
/// answered on its own thread of the `calls` pool, so a slow fan-out holds
/// up nothing behind it. Only the calls count to that pool's cap: a full
/// one never stops another channel being read, or its `hello` answered.
pub struct Calls {
    park: Arc<Park<Served>>,
    pool: Arc<Pool>,
}

impl Calls {
    /// Starts the poller, a thread named `name`, whose channels `read`
    /// reads and `calls` answers.
    pub fn start(name: &str, read: Arc<Pool>, calls: Arc<Pool>) -> std::io::Result<Arc<Self>> {
        let park = Park::new(read, NEVER_IDLE)?;
        park.grows(calls.clone());
        let pool = calls;
        {
            let park = park.clone();
            vendetta_instance::Builder::new()
                .name(name.into())
                .spawn(move || park.run())?;
        }
        Ok(Arc::new(Self { park, pool }))
    }

    /// Answers `stream`'s requests with `handle` until it ends.
    pub fn serve(&self, stream: UnixStream, handle: Arc<Handler>) -> Result<()> {
        // Its writer is the link's reader of channels, which never stops
        // reading for long; a frame begun comes whole at once.
        stream.set_write_timeout(Some(LOCAL_WRITE))?;
        stream.set_read_timeout(Some(LOCAL_WRITE))?;
        self.park.add(Served {
            writer: Arc::new(Mutex::new(stream.try_clone()?)),
            reader: BufReader::new(stream),
            handle,
            pool: self.pool.clone(),
        });
        Ok(())
    }

    /// Stops the poller: every channel ends.
    pub fn close(&self) {
        self.park.close();
    }

    /// Channels open now.
    pub fn len(&self) -> usize {
        self.park.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A channel parked between requests never lets go of anything.
const NEVER_IDLE: Duration = Duration::from_secs(365 * 24 * 3600);

/// One channel [`Calls`] serves.
struct Served {
    reader: BufReader<UnixStream>,
    writer: Arc<Mutex<UnixStream>>,
    handle: Arc<Handler>,
    pool: Arc<Pool>,
}

type Job = Box<dyn FnOnce() + Send>;

impl park::Connection for Served {
    fn fd(&self) -> std::os::fd::BorrowedFd<'_> {
        use std::os::fd::AsFd;
        self.reader.get_ref().as_fd()
    }

    /// Reads what it has: `hello` it answers itself, each other request
    /// on a thread of the calls pool, so none waits on another.
    fn serve(&mut self) -> bool {
        loop {
            let frame = match vendetta_protocol::read_frame(&mut self.reader) {
                Ok(Some(frame)) => frame,
                Ok(None) | Err(_) => return false,
            };
            if let Frame::Request { id, method, params } = frame {
                let writer = self.writer.clone();
                let answer = move |result| {
                    let frame = Frame::response(id, result, "The answer is too large");
                    let _ = vendetta_protocol::write_frame(&mut *writer.lock().unwrap(), &frame);
                };
                if method == "hello" {
                    answer(Ok(
                        json!({"protocol": vendetta_protocol::PROTOCOL, "tmux_socket": ""}),
                    ));
                } else {
                    let handle = self.handle.clone();
                    let call: Job = Box::new(move || answer(handle(&method, params)));
                    self.pool.run(call);
                }
            }
            if self.reader.buffer().is_empty() && !park::readable_now(self.fd()) {
                return true;
            }
        }
    }

    fn idle(&mut self) {}

    fn end(self) {
        let _ = self.reader.get_ref().shutdown(std::net::Shutdown::Both);
    }
}

vendetta_instance::instance_local! {
    /// This worker's link to its coordinator, while it is up.
    static LINK: std::sync::Mutex<Option<Arc<Link>>> = Mutex::new(None);
}

/// The coordinator's link while it is up.
pub fn set_link(link: Option<Arc<Link>>) {
    *LINK.lock().unwrap() = link;
}

pub fn link() -> Option<Arc<Link>> {
    LINK.lock().unwrap().clone().filter(|link| !link.closed())
}

/// Whether the coordinator's link is up.
pub fn linked() -> bool {
    link().is_some()
}

/// A store call to the coordinator (`projects_*`), refused
/// `coordinator_unreachable` while its link is down.
pub fn coordinator_call(method: &str, params: Value) -> Result<Value> {
    let link = link().ok_or_else(|| {
        anyhow::anyhow!(
            "{}: the coordinator cannot be reached",
            vendetta_protocol::rpc::coordinator::COORDINATOR_UNREACHABLE
        )
    })?;
    ask(&link, method, params, Duration::from_secs(20))
}

/// Asks the coordinator `method`, while this worker is linked.
pub fn ask_coordinator(method: &str, params: Value, timeout: Duration) -> Result<Value> {
    let link = link().ok_or_else(|| anyhow::anyhow!("The coordinator is not linked"))?;
    ask(&link, method, params, timeout)
}

/// Asks the coordinator, on a channel of this worker's.
pub fn ask(link: &Arc<Link>, method: &str, params: Value, timeout: Duration) -> Result<Value> {
    link.lease()?.call(method, params, timeout)
}

/// A schedule change or claim: the coordinator answers from its own state.
pub const SCHEDULE_TIME: Duration = Duration::from_secs(15);

/// A call on the coordinator's schedules (`schedules_commit`,
/// `schedules_claim`): refused `coordinator_unreachable` while it is down.
pub fn schedules(method: &str, params: Value) -> Result<Value> {
    let link = link().ok_or_else(|| {
        anyhow::anyhow!(
            "{}: the coordinator keeps the schedules, and it cannot be reached",
            vendetta_protocol::rpc::coordinator::COORDINATOR_UNREACHABLE
        )
    })?;
    ask(&link, method, params, SCHEDULE_TIME)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two ends joined in memory: what one queues, the other receives.
    fn pump(lines: Lines, to: Arc<Link>) {
        vendetta_instance::spawn(move || {
            while let Some(line) = lines.recv() {
                let line = Line::parse(&line).unwrap();
                let _ = to.received(line);
            }
        });
    }

    /// Channels served in-process, as the coordinator serves them.
    fn calls() -> Arc<Calls> {
        capped_calls(16)
    }

    /// [`calls`], answering `most` calls at once.
    fn capped_calls(most: usize) -> Arc<Calls> {
        let pool = |name, most| {
            Pool::new(
                name,
                Duration::from_secs(1),
                0,
                4,
                Duration::from_millis(2),
                most,
                false,
            )
        };
        Calls::start(
            "test calls",
            pool("test reading", usize::MAX),
            pool("test answering", most),
        )
        .unwrap()
    }

    fn end(side: Side, name: &'static str, events: SyncSender<Event>) -> (Arc<Link>, Lines) {
        let calls = calls();
        let handle: Arc<Handler> = Arc::new(move |method: &str, params| {
            Ok(json!({"answered_by": name, "method": method, "params": params}))
        });
        Link::new(
            side,
            Box::new(move || {
                let (near, far) = UnixStream::pair()?;
                calls.serve(far, handle.clone())?;
                Ok(near)
            }),
            Box::new(move |event| {
                let _ = events.send(event);
            }),
        )
    }

    /// This process's threads named `name`.
    fn threads_named(name: &str) -> usize {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok())
            .filter(|comm| comm.trim_end() == name)
            .count()
    }

    /// A request frame, as a channel's peer writes it.
    fn request(id: u64, method: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        let request = Frame::Request {
            id,
            method: method.into(),
            params: json!({}),
        };
        vendetta_protocol::write_frame(&mut bytes, &request).unwrap();
        bytes
    }

    /// The next answer on `stream`: its id and the method it answered.
    fn answer(stream: &mut BufReader<UnixStream>) -> (u64, Value) {
        match vendetta_protocol::read_frame(stream).unwrap() {
            Some(Frame::Response { id, result, .. }) => {
                let result = result.unwrap();
                (id, result.get("method").cloned().unwrap_or(result))
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    /// A channel to `calls`, whose reads give up after 10 s.
    fn channel(calls: &Calls, handle: &Arc<Handler>) -> BufReader<UnixStream> {
        let (near, far) = UnixStream::pair().unwrap();
        near.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        calls.serve(far, handle.clone()).unwrap();
        BufReader::new(near)
    }

    /// A handler whose `slow` calls wait to be released (10 s at most).
    fn held() -> (Arc<Handler>, mpsc::Sender<()>) {
        let (release, released) = mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let handle: Arc<Handler> = Arc::new(move |method: &str, _| {
            if method == "slow" {
                let waited = released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
                anyhow::ensure!(waited.is_ok(), "never released");
            }
            Ok(json!({"method": method}))
        });
        (handle, release)
    }

    #[test]
    fn idle_channels_hold_no_thread_and_a_slow_call_holds_up_none_behind_it() {
        let calls = calls();
        let (handle, release) = held();
        let mut channels: Vec<_> = (0..50).map(|_| channel(&calls, &handle)).collect();
        for channel in &mut channels {
            channel.get_mut().write_all(&request(1, "quick")).unwrap();
            assert_eq!(answer(channel), (1, json!("quick")));
        }
        // Two slow calls, one on a channel that asks again behind it, in
        // one write: the quick ones are answered while they wait.
        let both = [request(2, "slow"), request(3, "quick")].concat();
        channels[0].get_mut().write_all(&both).unwrap();
        channels[1]
            .get_mut()
            .write_all(&request(2, "slow"))
            .unwrap();
        assert_eq!(answer(&mut channels[0]), (3, json!("quick")));
        channels[2]
            .get_mut()
            .write_all(&request(2, "quick"))
            .unwrap();
        assert_eq!(answer(&mut channels[2]), (2, json!("quick")));
        release.send(()).unwrap();
        release.send(()).unwrap();
        assert_eq!(answer(&mut channels[0]), (2, json!("slow")));
        assert_eq!(answer(&mut channels[1]), (2, json!("slow")));
        // 50 idle channels: the poller and a few threads, never one each.
        let threads = threads_named("test answering") + threads_named("test reading");
        assert!(threads <= 8, "{threads} threads for 50 idle channels");
        assert_eq!(calls.len(), 50);
        drop(channels);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !calls.is_empty() {
            assert!(Instant::now() < deadline, "the channels never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
        calls.close();
    }

    #[test]
    fn a_full_calls_pool_still_reads_every_channel_and_answers_hello() {
        let calls = capped_calls(2);
        let (handle, release) = held();
        let mut channels: Vec<_> = (0..3).map(|_| channel(&calls, &handle)).collect();
        // Two slow calls fill the pool; a third call waits for one.
        for channel in &mut channels[..2] {
            channel.get_mut().write_all(&request(1, "slow")).unwrap();
        }
        channels[2]
            .get_mut()
            .write_all(&request(1, "quick"))
            .unwrap();
        // Another channel's hello is read and answered all the same.
        let mut late = channel(&calls, &handle);
        late.get_mut().write_all(&request(1, "hello")).unwrap();
        let (id, hello) = answer(&mut late);
        assert_eq!(
            (id, &hello["protocol"]),
            (1, &json!(vendetta_protocol::PROTOCOL))
        );
        release.send(()).unwrap();
        release.send(()).unwrap();
        assert_eq!(answer(&mut channels[2]), (1, json!("quick")));
        for channel in &mut channels[..2] {
            assert_eq!(answer(channel), (1, json!("slow")));
        }
        calls.close();
    }

    #[test]
    fn one_thread_per_link_reads_every_channel_and_ends_with_them() {
        let (to_worker, _worker_events) = mpsc::sync_channel(8);
        let (to_coordinator, _coordinator_events) = mpsc::sync_channel(8);
        let (worker, worker_out) = end(Side::Dialer, "worker", to_worker);
        let (coordinator, coordinator_out) = end(Side::Listener, "coordinator", to_coordinator);
        pump(worker_out, coordinator.clone());
        pump(coordinator_out, worker.clone());
        let mut streams = Vec::new();
        for _ in 0..20 {
            let stream = coordinator.open_stream().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            streams.push((BufReader::new(stream.try_clone().unwrap()), stream));
        }
        // Each asks in turn, and again, answered on its own channel.
        for round in 0..2 {
            for (index, (reader, writer)) in streams.iter_mut().enumerate() {
                let id = (round * 100 + index) as u64;
                let frame = Frame::Request {
                    id,
                    method: "hello".into(),
                    params: json!({}),
                };
                vendetta_protocol::write_frame(writer, &frame).unwrap();
                let Some(Frame::Response { id: answered, .. }) =
                    vendetta_protocol::read_frame(reader).unwrap()
                else {
                    panic!("no response");
                };
                assert_eq!(answered, id);
            }
        }
        // The worker's end serves 20 channels, the coordinator's has 20 streams: one reader each.
        assert_eq!(threads_named("link channels"), 2);
        drop(streams);
        let deadline = Instant::now() + Duration::from_secs(5);
        while threads_named("link channels") > 0 {
            assert!(
                Instant::now() < deadline,
                "the readers outlived their channels"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(coordinator.streams.lock().unwrap().is_empty());
    }

    #[test]
    fn an_opened_stream_carries_frames_both_ways_and_ends_with_its_channel() {
        let (to_worker, _worker_events) = mpsc::sync_channel(8);
        let (to_coordinator, _coordinator_events) = mpsc::sync_channel(8);
        let (worker, worker_out) = end(Side::Dialer, "worker", to_worker);
        let (coordinator, coordinator_out) = end(Side::Listener, "coordinator", to_coordinator);
        pump(worker_out, coordinator.clone());
        pump(coordinator_out, worker.clone());
        let stream = coordinator.open_stream().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream.try_clone().unwrap();
        for (id, method) in [(1, "hello"), (2, "list_agents")] {
            let frame = Frame::Request {
                id,
                method: method.into(),
                params: json!({}),
            };
            vendetta_protocol::write_frame(&mut writer, &frame).unwrap();
            let Some(Frame::Response { id: answered, .. }) =
                vendetta_protocol::read_frame(&mut reader).unwrap()
            else {
                panic!("no response");
            };
            assert_eq!(answered, id);
        }
        // The link's end ends the stream.
        coordinator.close();
        assert!(
            vendetta_protocol::read_frame(&mut reader)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_number_used_again_belongs_to_the_new_stream_alone() {
        let (to_worker, _worker_events) = mpsc::sync_channel(8);
        let (to_coordinator, _coordinator_events) = mpsc::sync_channel(8);
        let (worker, worker_out) = end(Side::Dialer, "worker", to_worker);
        let (coordinator, coordinator_out) = end(Side::Listener, "coordinator", to_coordinator);
        pump(worker_out, coordinator.clone());
        pump(coordinator_out, worker.clone());
        let first = coordinator.open_stream().unwrap();
        let c = *coordinator.streams.lock().unwrap().keys().next().unwrap();
        // Once it answers, the peer has the channel open.
        first
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let hello = Frame::Request {
            id: 1,
            method: "hello".into(),
            params: json!({}),
        };
        vendetta_protocol::write_frame(&mut first.try_clone().unwrap(), &hello).unwrap();
        vendetta_protocol::read_frame(&mut BufReader::new(first.try_clone().unwrap())).unwrap();
        // The peer ends it first; the number is free, and the next stream takes it.
        worker.received(Line::Close { c }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while coordinator.streams.lock().unwrap().contains_key(&c) {
            assert!(Instant::now() < deadline, "the peer's end did not arrive");
            std::thread::sleep(Duration::from_millis(10));
        }
        let second = coordinator.open_stream().unwrap();
        assert!(coordinator.streams.lock().unwrap().contains_key(&c));
        drop(first);
        second
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut writer = second.try_clone().unwrap();
        let mut reader = BufReader::new(second);
        // The first stream's end, however late, leaves the second working.
        // sleep-ok: a window for the first stream's late end, which must leave the second working.
        std::thread::sleep(Duration::from_millis(100));
        let frame = Frame::Request {
            id: 7,
            method: "hello".into(),
            params: json!({}),
        };
        vendetta_protocol::write_frame(&mut writer, &frame).unwrap();
        let Some(Frame::Response { id, .. }) = vendetta_protocol::read_frame(&mut reader).unwrap()
        else {
            panic!("no response");
        };
        assert_eq!(id, 7);
    }

    #[test]
    fn either_end_opens_channels_and_calls_the_other() {
        let (to_worker, worker_events) = mpsc::sync_channel(8);
        let (to_coordinator, coordinator_events) = mpsc::sync_channel(8);
        let (worker, worker_out) = end(Side::Dialer, "worker", to_worker);
        let (coordinator, coordinator_out) = end(Side::Listener, "coordinator", to_coordinator);
        pump(worker_out, coordinator.clone());
        pump(coordinator_out, worker.clone());
        let mut up = worker.lease().unwrap();
        let mut down = coordinator.lease().unwrap();
        let answer = up
            .call("fleet_list", json!({"x": 1}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(answer["answered_by"], "coordinator");
        assert_eq!(answer["params"], json!({"x": 1}));
        let answer = down
            .call("list_agents", json!({}), Duration::from_secs(5))
            .unwrap();
        assert_eq!(answer["answered_by"], "worker");
        // Many at once, each on its own channel.
        let calls: Vec<_> = (0..8)
            .map(|n| {
                let worker = worker.clone();
                vendetta_instance::spawn(move || {
                    worker
                        .lease()
                        .unwrap()
                        .call("m", json!({"n": n}), Duration::from_secs(5))
                        .unwrap()["params"]["n"]
                        .clone()
                })
            })
            .collect();
        let mut seen: Vec<i64> = calls
            .into_iter()
            .map(|c| c.join().unwrap().as_i64().unwrap())
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..8).collect::<Vec<_>>());
        worker.event(&Event::Agents);
        coordinator.event(&Event::History);
        assert_eq!(
            coordinator_events
                .recv_timeout(Duration::from_secs(5))
                .unwrap(),
            Event::Agents
        );
        assert_eq!(
            worker_events.recv_timeout(Duration::from_secs(5)).unwrap(),
            Event::History
        );
        // A closed link fails what waits, and refuses what comes.
        coordinator.close();
        assert!(
            down.call("list_agents", json!({}), Duration::from_secs(5))
                .is_err()
        );
        assert!(coordinator.lease().is_err());
    }

    #[test]
    fn a_pipe_carries_a_connection_to_the_peers_socket_until_the_link_ends() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.sock");
        let listener = UnixListener::bind(&path).unwrap();
        vendetta_instance::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                vendetta_instance::spawn(move || {
                    let mut writer = stream.try_clone().unwrap();
                    let _ = std::io::copy(&mut stream, &mut writer);
                });
            }
        });
        let (to_worker, _worker_events) = mpsc::sync_channel(8);
        let (to_coordinator, _coordinator_events) = mpsc::sync_channel(8);
        let (worker, worker_out) = end(Side::Dialer, "worker", to_worker);
        let (coordinator, coordinator_out) = end(Side::Listener, "coordinator", to_coordinator);
        // The coordinator joins each pipe the worker names to its socket, as
        // `serve.rs` does for `connect`.
        {
            let coordinator = coordinator.clone();
            let path = path.clone();
            vendetta_instance::spawn(move || {
                while let Some(line) = worker_out.recv() {
                    match Line::parse(&line).unwrap() {
                        Line::Other(Own::Connect {
                            s, target, socket, ..
                        }) => coordinator.join_pipe(
                            s,
                            (target == "host" && socket == "claude.sock").then(|| path.clone()),
                        ),
                        line => {
                            let _ = coordinator.received(line);
                        }
                    }
                }
            });
        }
        pump(coordinator_out, worker.clone());
        let clients: Vec<_> = (0..8)
            .map(|n| {
                let (client, near) = UnixStream::pair().unwrap();
                worker.open_pipe("host", "claude.sock", near).unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let sent = vec![n as u8; 300 * 1024];
                let mut writer = client.try_clone().unwrap();
                let body = sent.clone();
                vendetta_instance::spawn(move || writer.write_all(&body).unwrap());
                let mut echoed = vec![0; sent.len()];
                (&client).read_exact(&mut echoed).unwrap();
                assert!(echoed == sent, "connection {n} got other bytes back");
                client
            })
            .collect();
        assert_eq!(worker.pipes(), 8);
        // A socket the peer has none of: refused, the client sees its end.
        let (refused, near) = UnixStream::pair().unwrap();
        worker.open_pipe("host", "other.sock", near).unwrap();
        refused
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        assert_eq!((&refused).read(&mut [0; 1]).unwrap(), 0);
        // The link ends: every connection ends with it, on both ends.
        worker.close();
        coordinator.close();
        for client in &clients {
            let mut rest = Vec::new();
            assert_eq!((&*client).read_to_end(&mut rest).unwrap(), 0);
        }
        assert_eq!((worker.pipes(), coordinator.pipes()), (0, 0));
        let (_late, near) = UnixStream::pair().unwrap();
        assert!(worker.open_pipe("host", "claude.sock", near).is_err());
    }

    #[test]
    fn a_peer_slow_to_read_closes_the_link_at_the_byte_bound_not_only_the_line_bound() {
        let (link, lines) = Link::bounded(
            Side::Listener,
            Box::new(|| bail!("no channels here")),
            Box::new(|_| {}),
            1000,
        );
        link.send_bytes(vec![b'x'; 600]).unwrap();
        // Taken by the link's thread: its bytes no longer count.
        assert_eq!(lines.try_recv().map(|line| line.len()), Some(600));
        link.send_bytes(vec![b'x'; 600]).unwrap();
        // Two lines, far under the line bound, past the byte bound.
        let error = link.send_bytes(vec![b'x'; 600]).unwrap_err();
        assert!(error.to_string().contains("stopped reading"), "{error}");
        assert!(link.closed());
    }

    #[test]
    fn resumable_pipes_survive_link_replacement_over_wire() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("claude.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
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

        let wire_pump = |link: Arc<Link>,
                         out: Lines,
                         path: PathBuf,
                         held: Arc<Mutex<HashMap<String, SuspendedPipe>>>| {
            vendetta_instance::spawn(move || {
                while let Some(line) = out.recv() {
                    match Line::parse(&line).unwrap() {
                        Line::Other(Own::Connect {
                            s,
                            target,
                            socket,
                            id,
                        }) => link.join_pipe_resumable(
                            s,
                            id,
                            &target,
                            &socket,
                            (target == "host" && socket == "claude.sock").then(|| path.clone()),
                        ),
                        Line::Other(Own::ResumePipe {
                            s,
                            id,
                            rx_written,
                            wrote_eof,
                        }) => {
                            if let Some(pipe) = held.lock().unwrap().remove(&id) {
                                link.resume_accepted(s, pipe, rx_written, wrote_eof);
                            } else {
                                link.refuse_pipe(s, "missing");
                            }
                        }
                        Line::Other(Own::ResumedPipe {
                            s,
                            rx_written,
                            wrote_eof,
                        }) => link.finish_resume_open(s, rx_written, wrote_eof),
                        line => {
                            let _ = link.received(line);
                        }
                    }
                }
            });
        };

        let (to_worker1, _) = mpsc::sync_channel(8);
        let (to_coord1, _) = mpsc::sync_channel(8);
        let (worker1, worker_out1) = end(Side::Dialer, "worker1", to_worker1);
        let (coord1, coord_out1) = end(Side::Listener, "coord1", to_coord1);
        let held = Arc::new(Mutex::new(HashMap::new()));
        wire_pump(coord1.clone(), worker_out1, path.clone(), held.clone());
        wire_pump(worker1.clone(), coord_out1, path.clone(), held.clone());

        let (client, near) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        worker1.open_pipe("host", "claude.sock", near).unwrap();
        let part1 = vec![0x41u8; 160 * 1024];
        (&client).write_all(&part1).unwrap();
        let mut got1 = vec![0u8; part1.len()];
        (&client).read_exact(&mut got1).unwrap();
        assert_eq!(got1, part1);

        let w_suspended = worker1.suspend();
        let c_suspended = coord1.suspend();
        assert_eq!(w_suspended.len(), 1);
        assert_eq!(c_suspended.len(), 1);
        for pipe in c_suspended {
            held.lock().unwrap().insert(pipe.id.clone(), pipe);
        }

        let (to_worker2, _) = mpsc::sync_channel(8);
        let (to_coord2, _) = mpsc::sync_channel(8);
        let (worker2, worker_out2) = end(Side::Dialer, "worker2", to_worker2);
        let (coord2, coord_out2) = end(Side::Listener, "coord2", to_coord2);
        wire_pump(coord2.clone(), worker_out2, path.clone(), held.clone());
        wire_pump(worker2.clone(), coord_out2, path.clone(), held.clone());
        worker2.resume_pipes(w_suspended);

        let part2 = vec![0x5au8; 256 * 1024];
        (&client).write_all(&part2).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut got2 = Vec::new();
        (&client).read_to_end(&mut got2).unwrap();
        assert_eq!(got2, part2);
        worker2.close();
        coord2.close();
    }

    #[test]
    fn overflow_with_resumable_pipes_suspends_instead_of_closing() {
        let (link, _lines) = Link::bounded(
            Side::Dialer,
            Box::new(|| bail!("no channels here")),
            Box::new(|_| {}),
            1000,
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sock");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let (_client, near) = UnixStream::pair().unwrap();
        link.open_pipe("host", "claude.sock", near).unwrap();
        link.send_bytes(vec![b'x'; 600]).unwrap();
        let err = link.send_bytes(vec![b'x'; 600]).unwrap_err();
        assert!(err.to_string().contains("stopped reading"), "{err}");
        assert!(link.closed());
        let suspended = link.suspend();
        assert_eq!(
            suspended.len(),
            1,
            "overflow should preserve resumable pipe"
        );
    }

    #[test]
    fn protocol_6_peer_gets_plain_connect_and_no_resume_lines() {
        let (to_worker, _) = mpsc::sync_channel(8);
        let (worker, out) = end(Side::Dialer, "worker-6", to_worker);
        worker.set_resumable_pipes(false);
        let (_client, near) = UnixStream::pair().unwrap();
        worker.open_pipe("host", "claude.sock", near).unwrap();
        let line = String::from_utf8(out.recv().unwrap()).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert!(
            parsed["connect"].get("id").is_none(),
            "protocol 6 Connect must not emit id field: {line}"
        );
        let welcome_v6 = String::from_utf8(
            Line::Other(Own::Welcome {
                worker_id: "0123456789abcdef".into(),
                build: vendetta_protocol::BuildInfo::default(),
                master: None,
                proxies: Default::default(),
                protocol: None,
            })
            .to_vec()
            .unwrap(),
        )
        .unwrap();
        let v6_json: serde_json::Value = serde_json::from_str(&welcome_v6).unwrap();
        assert!(
            v6_json["welcome"].get("protocol").is_none(),
            "protocol 6 Welcome must omit protocol field: {welcome_v6}"
        );
        assert!(worker.suspend().is_empty());
    }

    /// Requests through two links' pipes, one at a time, each on a pipe of
    /// its own to a server that answers 64 bytes once the request ended: p50
    /// and p99. `cargo test --release -p vendetta-base pipe_requests_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn pipe_requests_bench() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proxy.sock");
        let listener = UnixListener::bind(&path).unwrap();
        vendetta_instance::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                vendetta_instance::spawn(move || {
                    let _ = std::io::copy(&mut &stream, &mut std::io::sink());
                    let _ = (&stream).write_all(&[2u8; 64]);
                });
            }
        });
        let (to_worker, _worker_events) = mpsc::sync_channel(8);
        let (to_coordinator, _coordinator_events) = mpsc::sync_channel(8);
        let (worker, worker_out) = end(Side::Dialer, "worker", to_worker);
        let (coordinator, coordinator_out) = end(Side::Listener, "coordinator", to_coordinator);
        {
            let coordinator = coordinator.clone();
            let path = path.clone();
            vendetta_instance::spawn(move || {
                while let Some(line) = worker_out.recv() {
                    match Line::parse(&line).unwrap() {
                        Line::Other(Own::Connect { s, .. }) => {
                            coordinator.join_pipe(s, Some(path.clone()))
                        }
                        line => {
                            let _ = coordinator.received(line);
                        }
                    }
                }
            });
        }
        pump(coordinator_out, worker.clone());
        for (size, count) in [(1 << 10, 1000), (64 << 10, 1000), (4 << 20, 100)] {
            let body = vec![1u8; size];
            let mut times = Vec::new();
            for _ in 0..count {
                let at = Instant::now();
                let (client, near) = UnixStream::pair().unwrap();
                worker.open_pipe("host", "claude.sock", near).unwrap();
                (&client).write_all(&body).unwrap();
                client.shutdown(std::net::Shutdown::Write).unwrap();
                let mut answer = Vec::new();
                (&client).read_to_end(&mut answer).unwrap();
                assert_eq!(answer.len(), 64);
                times.push(at.elapsed());
            }
            times.sort();
            println!(
                "BENCH link request {} KiB: p50 {} us, p99 {} us",
                size >> 10,
                times[times.len() / 2].as_micros(),
                times[times.len() * 99 / 100].as_micros()
            );
        }
    }
}
