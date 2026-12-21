//! Socket I/O that ends by one deadline, however slowly the peer answers,
//! trickles, or reads: a socket timeout restarts on every byte that moves.

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    net::{RecvFlags, SendFlags, recv, send},
};
use std::{
    io::{self, Read, Write},
    os::fd::{AsFd, BorrowedFd},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

/// What is left until `deadline`; a [`io::ErrorKind::TimedOut`] error once it passed.
pub fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "deadline passed"))
}

/// Reads and writes on a socket, all of them done by one deadline. Each waits
/// in `poll` for what is left and never blocks in the call itself, so a
/// socket's own timeouts, shared with its clones, are left alone.
pub struct Within<'a> {
    fd: BorrowedFd<'a>,
    deadline: Instant,
}

impl<'a> Within<'a> {
    pub fn new(socket: &'a impl AsFd, deadline: Instant) -> Self {
        Self {
            fd: socket.as_fd(),
            deadline,
        }
    }

    /// Waits until the socket is ready for `events`, or has ended.
    fn wait(&self, events: PollFlags) -> io::Result<()> {
        loop {
            let left = Timespec::try_from(remaining(self.deadline)?)
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
            match poll(
                &mut [PollFd::from_borrowed_fd(self.fd, events)],
                Some(&left),
            ) {
                // Timed out: the next pass sees the deadline gone.
                Ok(0) | Err(Errno::INTR) => continue,
                Ok(_) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
    }
}

/// For `send`: not blocking; on Linux, no `SIGPIPE` either (elsewhere only
/// Rust's ignoring it spares the process).
#[cfg(target_os = "linux")]
pub const SEND: SendFlags = SendFlags::DONTWAIT.union(SendFlags::NOSIGNAL);
/// macOS ignores `MSG_DONTWAIT` when sending and blocks. `MSG_NBIO`, which
/// neither `libc` nor `rustix` names, it does heed, and unlike `O_NONBLOCK`
/// it leaves the socket's clones alone.
#[cfg(not(target_os = "linux"))]
pub const SEND: SendFlags = SendFlags::DONTWAIT.union(SendFlags::from_bits_retain(0x20000));

impl Read for Within<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.wait(PollFlags::IN)?;
            match recv(self.fd, &mut *buf, RecvFlags::DONTWAIT) {
                Ok((read, _)) => return Ok(read),
                Err(Errno::AGAIN | Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Write for Within<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.wait(PollFlags::OUT)?;
            match send(self.fd, buf, SEND) {
                Ok(written) => return Ok(written),
                Err(Errno::AGAIN | Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Connects to the Unix socket at `path` by `deadline`: a server whose
/// backlog is full, as one that stopped accepting, would hold a blocking
/// connect for as long as it stays so. The stream returned blocks.
pub fn connect(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
    loop {
        remaining(deadline)?;
        if let Some(stream) = try_connect(path)? {
            stream.set_nonblocking(false)?;
            return Ok(stream);
        }
        std::thread::sleep(remaining(deadline)?.min(CONNECT_AGAIN));
    }
}

/// How long to wait before connecting again to a server whose backlog was full.
pub const CONNECT_AGAIN: Duration = Duration::from_millis(10);

/// One nonblocking connect to the Unix socket at `path`: on Linux, none
/// while the server's backlog is full, to ask again after [`CONNECT_AGAIN`].
/// The stream returned does not block.
#[cfg(target_os = "linux")]
pub fn try_connect(path: &Path) -> io::Result<Option<UnixStream>> {
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType, socket_with};
    let address = SocketAddrUnix::new(path)?;
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )?;
    match rustix::net::connect(&fd, &address) {
        Ok(()) => Ok(Some(UnixStream::from(fd))),
        // A full backlog refuses a nonblocking connect at once.
        Err(Errno::AGAIN | Errno::INTR) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// On macOS and the other kqueue platforms a full backlog refuses a connect
/// at once with `ECONNREFUSED`, as a socket no one listens on does: the two
/// cannot be told apart, so this never returns none, and a full backlog is
/// an error rather than a wait.
#[cfg(not(target_os = "linux"))]
pub fn try_connect(path: &Path) -> io::Result<Option<UnixStream>> {
    let stream = UnixStream::connect(path)?;
    stream.set_nonblocking(true)?;
    Ok(Some(stream))
}

/// Runs a cut, such as shutting a socket, once a wait passes, unless
/// [`CutOff::done`] comes first: for work that takes no deadline of its own,
/// such as a library's handshake over a stream it owns.
pub struct CutOff {
    done: std::sync::mpsc::Sender<()>,
    cut: std::thread::JoinHandle<bool>,
}

impl CutOff {
    pub fn after(wait: Duration, cut: impl FnOnce() + Send + 'static) -> io::Result<Self> {
        let (done, finished) = std::sync::mpsc::channel::<()>();
        let cut = vendetta_instance::Builder::new()
            .name("cut off".into())
            .spawn(move || {
                let late = matches!(
                    finished.recv_timeout(wait),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                );
                if late {
                    cut();
                }
                late
            })?;
        Ok(Self { done, cut })
    }

    /// Ends the wait: whether the cut came first.
    pub fn done(self) -> bool {
        drop(self.done);
        self.cut.join().unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;

    const DEADLINE: Duration = Duration::from_millis(200);
    /// How far past its deadline a call may end on a loaded host.
    const SLACK: Duration = Duration::from_secs(3);

    fn timed_out(result: io::Result<impl std::fmt::Debug>, started: Instant) {
        let error = result.expect_err("the call ends by its deadline");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        let took = started.elapsed();
        assert!(took >= DEADLINE && took < DEADLINE + SLACK, "{took:?}");
    }

    #[test]
    fn a_peer_that_never_answers_ends_the_read_by_its_deadline() {
        let (near, _far) = UnixStream::pair().unwrap();
        let started = Instant::now();
        let mut byte = [0];
        timed_out(
            Within::new(&near, started + DEADLINE).read(&mut byte),
            started,
        );
    }

    #[test]
    fn a_trickling_peer_does_not_stretch_the_deadline() {
        let (near, far) = UnixStream::pair().unwrap();
        let trickle = std::thread::spawn(move || {
            // A byte at a time, well inside any per-read timeout, never a line.
            while (&far).write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let started = Instant::now();
        let mut line = Vec::new();
        let read =
            io::BufReader::new(Within::new(&near, started + DEADLINE)).read_until(b'\n', &mut line);
        timed_out(read, started);
        assert!(!line.is_empty(), "the peer did trickle");
        drop(near);
        trickle.join().unwrap();
    }

    #[test]
    fn a_peer_that_stops_reading_ends_the_write_by_its_deadline() {
        let (near, _far) = UnixStream::pair().unwrap();
        let started = Instant::now();
        let written = Within::new(&near, started + DEADLINE).write_all(&vec![0; 64 * 1024 * 1024]);
        timed_out(written, started);
    }

    #[test]
    fn a_cut_off_runs_only_past_its_wait() {
        let (near, _far) = UnixStream::pair().unwrap();
        let shut = near.try_clone().unwrap();
        let cut = CutOff::after(DEADLINE, move || {
            let _ = shut.shutdown(std::net::Shutdown::Both);
        })
        .unwrap();
        let started = Instant::now();
        // A blocking read with no timeout ends once the cut shuts the socket.
        assert_eq!((&near).read(&mut [0]).unwrap(), 0);
        assert!(started.elapsed() < DEADLINE + SLACK);
        assert!(cut.done());
        let early = CutOff::after(SLACK, || panic!("cut after done")).unwrap();
        assert!(!early.done());
    }

    #[test]
    fn a_peer_that_answers_is_read_whole() {
        let (near, far) = UnixStream::pair().unwrap();
        let deadline = Instant::now() + SLACK;
        Within::new(&far, deadline).write_all(b"hello\n").unwrap();
        let mut line = String::new();
        io::BufReader::new(Within::new(&near, deadline))
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "hello\n");
        drop(far);
        let mut rest = Vec::new();
        Within::new(&near, deadline).read_to_end(&mut rest).unwrap();
        assert!(rest.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_server_that_stops_accepting_ends_the_connect_by_its_deadline() {
        let directory = std::env::temp_dir().join(format!("bounded-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("full.sock");
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        // The smallest backlog, never accepted from.
        rustix::net::listen(&listener, 0).unwrap();
        let mut queued = Vec::new();
        let started = loop {
            let started = Instant::now();
            match connect(&path, started + DEADLINE) {
                Ok(stream) => queued.push(stream),
                result => {
                    timed_out(result, started);
                    break started;
                }
            }
            assert!(queued.len() < 16, "the backlog never filled");
        };
        assert!(started.elapsed() < DEADLINE + SLACK);
        let _ = std::fs::remove_dir_all(&directory);
    }
}
