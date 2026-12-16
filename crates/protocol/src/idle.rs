//! Connections to a plugin's socket kept open between calls: a call takes one
//! that is still sound, or the caller connects; a call answered whole gives it
//! back. Connecting per call cost a connect, a peer check, a `/proc` read and
//! a thread in the plugin each time.

use std::{
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::Mutex,
    time::{Duration, Instant},
};

/// The idle connections to one socket.
#[derive(Debug)]
pub struct Idle {
    streams: Mutex<Vec<(UnixStream, Instant)>>,
    /// The most kept at once.
    most: usize,
    /// How long one is kept unused: well inside any idle limit of the server's.
    keep: Duration,
}

impl Idle {
    /// At most `most` connections, each kept `keep` unused.
    pub const fn new(most: usize, keep: Duration) -> Self {
        Self {
            streams: Mutex::new(Vec::new()),
            most,
            keep,
        }
    }

    /// The newest kept connection the server has neither closed nor written
    /// to unasked; older ones go.
    pub fn take(&self) -> Option<UnixStream> {
        let mut streams = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        streams.retain(|(_, since)| since.elapsed() < self.keep);
        while let Some((stream, _)) = streams.pop() {
            if quiet(&stream) {
                return Some(stream);
            }
        }
        None
    }

    /// `stream`, after a call it answered whole, kept for the next.
    pub fn give(&self, stream: UnixStream) {
        let mut streams = self.streams.lock().unwrap_or_else(|e| e.into_inner());
        if streams.len() < self.most {
            streams.push((stream, Instant::now()));
        }
    }

    /// How many are kept now.
    pub fn len(&self) -> usize {
        self.streams.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Nothing to read and not closed: a connection between calls.
fn quiet(stream: &UnixStream) -> bool {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid pollfd for an open descriptor, for the call's length.
    let ready = unsafe { libc::poll(&mut fd, 1, 0) };
    ready == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_kept_connection_is_reused_until_its_peer_closes_or_writes_unasked() {
        let idle = Idle::new(2, Duration::from_secs(30));
        let (ours, theirs) = UnixStream::pair().unwrap();
        idle.give(ours);
        let ours = idle.take().expect("a quiet connection is reused");
        idle.give(ours);
        (&theirs).write_all(b"late\n").unwrap();
        assert!(idle.take().is_none(), "one with unasked bytes goes");
        let (ours, theirs) = UnixStream::pair().unwrap();
        idle.give(ours);
        drop(theirs);
        assert!(idle.take().is_none(), "one its peer closed goes");
    }

    #[test]
    fn at_most_so_many_are_kept_and_none_past_its_time() {
        let idle = Idle::new(1, Duration::from_secs(30));
        let pairs: Vec<_> = (0..2).map(|_| UnixStream::pair().unwrap()).collect();
        for (ours, _) in &pairs {
            idle.give(ours.try_clone().unwrap());
        }
        assert_eq!(idle.len(), 1);
        let stale = Idle::new(1, Duration::ZERO);
        stale.give(pairs[0].0.try_clone().unwrap());
        assert!(stale.take().is_none());
    }
}
