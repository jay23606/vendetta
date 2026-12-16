//! A link's local channel streams, read by one thread: each line one of them
//! writes goes to the peer as a frame of its channel, in order, and its end
//! closes the channel. The thread runs while any stream is open.

use super::{Line, Link};
use std::{
    collections::HashMap,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    sync::{Arc, Mutex, Weak},
};

/// Bytes read from one stream before the others get their turn.
const TURN: usize = 1 << 20;
const WAKE: u64 = u64::MAX;

/// Whose stream it is, as its end closes its channel.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    /// A channel the peer opened, which this end serves.
    Served { c: u32 },
    /// A channel this end opened as a stream ([`Link::open_stream`]).
    Opened { c: u32, generation: u64 },
}

struct Stream {
    kind: Kind,
    stream: UnixStream,
    /// Read but not yet a whole line.
    partial: Vec<u8>,
}

#[derive(Default)]
struct State {
    streams: HashMap<u64, Stream>,
    next: u64,
    /// The reading thread runs.
    running: bool,
}

pub(super) struct Forwards {
    epoll: OwnedFd,
    wake: OwnedFd,
    state: Mutex<State>,
}

impl Forwards {
    pub(super) fn new() -> std::io::Result<Self> {
        // SAFETY: neither call takes pointers; their results are checked.
        let (epoll, wake) = unsafe {
            (
                libc::epoll_create1(libc::EPOLL_CLOEXEC),
                libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK),
            )
        };
        if epoll < 0 || wake < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: descriptors just made, each owned here alone.
        let (epoll, wake) = unsafe { (OwnedFd::from_raw_fd(epoll), OwnedFd::from_raw_fd(wake)) };
        ctl(&epoll, libc::EPOLL_CTL_ADD, wake.as_raw_fd(), WAKE)?;
        Ok(Self {
            epoll,
            wake,
            state: Mutex::default(),
        })
    }

    /// Reads `stream` for `link` until it ends.
    pub(super) fn add(
        &self,
        link: &Arc<Link>,
        kind: Kind,
        stream: UnixStream,
    ) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap();
        let key = state.next;
        state.next += 1;
        ctl(&self.epoll, libc::EPOLL_CTL_ADD, stream.as_raw_fd(), key)?;
        state.streams.insert(
            key,
            Stream {
                kind,
                stream,
                partial: Vec::new(),
            },
        );
        if !state.running {
            let link = Arc::downgrade(link);
            vendetta_instance::Builder::new()
                .name("link channels".into())
                .spawn(move || run(&link))
                .inspect_err(|_| {
                    if let Some(stream) = state.streams.remove(&key) {
                        let _ = ctl(
                            &self.epoll,
                            libc::EPOLL_CTL_DEL,
                            stream.stream.as_raw_fd(),
                            0,
                        );
                    }
                })?;
            state.running = true;
        }
        Ok(())
    }

    /// Wakes the reading thread, to see whether its link is gone.
    pub(super) fn poke(&self) {
        let one = 1u64;
        // SAFETY: eight bytes from a live u64 to an open eventfd.
        unsafe { libc::write(self.wake.as_raw_fd(), (&raw const one).cast(), 8) };
    }
}

fn run(link: &Weak<Link>) {
    let mut events = [libc::epoll_event { events: 0, u64: 0 }; 64];
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let Some(forwards) = link.upgrade().map(|link| link.forwards.clone()) else {
            return;
        };
        // SAFETY: a buffer of `events.len()` entries for the call's length.
        let ready = unsafe {
            libc::epoll_wait(
                forwards.epoll.as_raw_fd(),
                events.as_mut_ptr(),
                events.len() as i32,
                -1,
            )
        };
        let Some(link) = link.upgrade() else {
            return;
        };
        for event in events.iter().take(ready.max(0) as usize) {
            let key = event.u64;
            if key == WAKE {
                let mut count = 0u64;
                // SAFETY: eight bytes into a live u64 from an open eventfd.
                unsafe { libc::read(forwards.wake.as_raw_fd(), (&raw mut count).cast(), 8) };
                continue;
            }
            let taken = forwards.state.lock().unwrap().streams.remove(&key);
            let Some(mut stream) = taken else { continue };
            match read(&link, &mut stream, &mut chunk) {
                Ok(true) => {
                    forwards.state.lock().unwrap().streams.insert(key, stream);
                }
                ended => {
                    let _ = ctl(
                        &forwards.epoll,
                        libc::EPOLL_CTL_DEL,
                        stream.stream.as_raw_fd(),
                        0,
                    );
                    link.ended(stream.kind, ended.err());
                }
            }
        }
        let mut state = forwards.state.lock().unwrap();
        if state.streams.is_empty() {
            state.running = false;
            return;
        }
    }
}

/// Sends each whole line `stream` has written; false at its end, and the
/// error that ended it.
fn read(link: &Link, stream: &mut Stream, chunk: &mut [u8]) -> Result<bool, String> {
    let c = match stream.kind {
        Kind::Served { c } | Kind::Opened { c, .. } => c,
    };
    let mut taken = 0;
    while taken < TURN {
        // SAFETY: a buffer of `chunk.len()` bytes for the call's length.
        let read = unsafe {
            libc::recv(
                stream.stream.as_raw_fd(),
                chunk.as_mut_ptr().cast(),
                chunk.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if read < 0 {
            let error = std::io::Error::last_os_error();
            match error.kind() {
                std::io::ErrorKind::WouldBlock => return Ok(true),
                std::io::ErrorKind::Interrupted => continue,
                _ => return Err(error.to_string()),
            }
        }
        if read == 0 {
            if stream.partial.is_empty() {
                return Ok(false);
            }
            return Err("Link ended inside a line".into());
        }
        let read = read as usize;
        taken += read;
        let mut start = 0;
        let bytes = &chunk[..read];
        while let Some(at) = bytes[start..].iter().position(|byte| *byte == b'\n') {
            let end = start + at;
            let line = if stream.partial.is_empty() {
                &bytes[start..end]
            } else {
                stream.partial.extend_from_slice(&bytes[start..end]);
                &stream.partial[..]
            };
            if line.len() > vendetta_link::MAX_LINE - 1 {
                return Err("Link line is too large".into());
            }
            if link.send_bytes(vendetta_link::frame_line(c, line)).is_err() {
                return Ok(false);
            }
            stream.partial.clear();
            start = end + 1;
        }
        stream.partial.extend_from_slice(&bytes[start..]);
        if stream.partial.len() > vendetta_link::MAX_LINE {
            return Err("Link line is too large".into());
        }
    }
    Ok(true)
}

impl Link {
    /// A local stream of channel `kind` ended: its channel closes.
    fn ended(&self, kind: Kind, error: Option<String>) {
        match kind {
            Kind::Served { c } => {
                {
                    let mut served = self.served.lock().unwrap();
                    served.remove(&c);
                    self.channels.ended(c);
                }
                let _ = self.send(&Line::Closed { c, error });
            }
            Kind::Opened { c, generation } => {
                // Still this stream's: this end ends it. Gone, or the number another
                // stream's since: the peer or the link ended it first.
                let mut streams = self.streams.lock().unwrap();
                if streams.get(&c).is_some_and(|(at, _)| *at == generation) {
                    streams.remove(&c);
                    drop(streams);
                    let _ = self.send(&Line::Close { c });
                }
            }
        }
    }
}

fn ctl(epoll: &OwnedFd, op: i32, fd: RawFd, key: u64) -> std::io::Result<()> {
    let mut event = libc::epoll_event {
        events: (libc::EPOLLIN | libc::EPOLLRDHUP) as u32,
        u64: key,
    };
    // SAFETY: one valid epoll_event for the call's length.
    if unsafe { libc::epoll_ctl(epoll.as_raw_fd(), op, fd, &mut event) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
