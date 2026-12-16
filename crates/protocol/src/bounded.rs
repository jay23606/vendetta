//! Socket I/O that ends by one deadline, however slowly the peer answers,
//! trickles, or reads: a socket timeout restarts on every byte that moves.

use std::{
    io::{self, Read, Write},
    os::fd::{AsFd, AsRawFd, BorrowedFd},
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
    fn wait(&self, events: libc::c_short) -> io::Result<()> {
        loop {
            let left = remaining(self.deadline)?;
            let milliseconds = i32::try_from(left.as_micros().div_ceil(1000)).unwrap_or(i32::MAX);
            let mut fd = libc::pollfd {
                fd: self.fd.as_raw_fd(),
                events,
                revents: 0,
            };
            // SAFETY: one valid pollfd for a descriptor borrowed for this call.
            match unsafe { libc::poll(&mut fd, 1, milliseconds) } {
                // Timed out: the next pass sees the deadline gone.
                0 => continue,
                ready if ready > 0 => return Ok(()),
                _ => {
                    let error = io::Error::last_os_error();
                    if error.kind() != io::ErrorKind::Interrupted {
                        return Err(error);
                    }
                }
            }
        }
    }
}

/// Not blocking, and no `SIGPIPE` where the platform can say so per call.
#[cfg(target_os = "linux")]
const SEND: libc::c_int = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
#[cfg(not(target_os = "linux"))]
const SEND: libc::c_int = libc::MSG_DONTWAIT;

/// Whether a call that moved nothing should wait and try again.
fn again(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

impl Read for Within<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.wait(libc::POLLIN)?;
            // SAFETY: writes at most `buf.len()` bytes into `buf`.
            let read = unsafe {
                libc::recv(
                    self.fd.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if read >= 0 {
                return Ok(read as usize);
            }
            let error = io::Error::last_os_error();
            if !again(&error) {
                return Err(error);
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
            self.wait(libc::POLLOUT)?;
            // SAFETY: reads at most `buf.len()` bytes from `buf`.
            let written =
                unsafe { libc::send(self.fd.as_raw_fd(), buf.as_ptr().cast(), buf.len(), SEND) };
            if written >= 0 {
                return Ok(written as usize);
            }
            let error = io::Error::last_os_error();
            if !again(&error) {
                return Err(error);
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
#[cfg(target_os = "linux")]
pub fn connect(path: &Path, deadline: Instant) -> io::Result<UnixStream> {
    use std::os::{
        fd::{FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    };
    let bytes = path.as_os_str().as_bytes();
    // SAFETY: an all-zero sockaddr_un is valid.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if bytes.contains(&0) || bytes.len() >= address.sun_path.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid socket path",
        ));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (slot, byte) in address.sun_path.iter_mut().zip(bytes) {
        *slot = *byte as libc::c_char;
    }
    let length = (std::mem::size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    loop {
        remaining(deadline)?;
        // SAFETY: creates a descriptor this function owns at once.
        let fd = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` is a new descriptor with no other owner.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: `address` is a valid sockaddr_un of `length` bytes.
        let connected =
            unsafe { libc::connect(fd.as_raw_fd(), (&raw const address).cast(), length) };
        if connected == 0 {
            let stream = UnixStream::from(fd);
            stream.set_nonblocking(false)?;
            return Ok(stream);
        }
        let error = io::Error::last_os_error();
        // A full backlog refuses a nonblocking connect at once: ask again.
        if !again(&error) {
            return Err(error);
        }
        drop(fd);
        std::thread::sleep(remaining(deadline)?.min(Duration::from_millis(10)));
    }
}

#[cfg(not(target_os = "linux"))]
pub fn connect(path: &Path, _: Instant) -> io::Result<UnixStream> {
    UnixStream::connect(path)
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
        // SAFETY: a listening socket this test owns.
        assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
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
