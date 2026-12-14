//! Passing open descriptors and state across process restarts over a private
//! Unix domain socket (`SCM_RIGHTS`).
use anyhow::{Context, Result, ensure};
use std::{
    io::{ErrorKind, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{
            fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const MAX_META: usize = 16 * 1024 * 1024;
const MAX_FDS: usize = 4096;
const BATCH: usize = 64;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const ACK: u8 = 1;

/// Sends `meta` and `fds` over `stream` in bounded `SCM_RIGHTS` batches.
pub fn send_fds(stream: &UnixStream, meta: &[u8], fds: &[RawFd]) -> Result<()> {
    ensure!(meta.len() <= MAX_META, "Handover metadata is too large");
    ensure!(fds.len() <= MAX_FDS, "Too many handover descriptors");
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut header = [0u8; 8];
    header[..4].copy_from_slice(&(meta.len() as u32).to_le_bytes());
    header[4..8].copy_from_slice(&(fds.len() as u32).to_le_bytes());
    let mut writer = stream;
    writer.write_all(&header)?;
    writer.write_all(meta)?;
    for chunk in fds.chunks(BATCH) {
        send_batch(stream, chunk)?;
    }
    Ok(())
}

/// Receives metadata and `OwnedFd`s sent by [`send_fds`].
pub fn recv_fds(stream: &UnixStream) -> Result<(Vec<u8>, Vec<OwnedFd>)> {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let mut header = [0u8; 8];
    let mut reader = stream;
    reader.read_exact(&mut header)?;
    let meta_len = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let fd_count = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    ensure!(meta_len <= MAX_META, "Handover metadata is too large");
    ensure!(fd_count <= MAX_FDS, "Too many handover descriptors");
    let mut meta = vec![0u8; meta_len];
    reader.read_exact(&mut meta)?;
    let mut fds = Vec::with_capacity(fd_count);
    while fds.len() < fd_count {
        let want = (fd_count - fds.len()).min(BATCH);
        fds.extend(recv_batch(stream, want)?);
    }
    Ok((meta, fds))
}

fn send_batch(stream: &UnixStream, fds: &[RawFd]) -> Result<()> {
    let payload_bytes = std::mem::size_of_val(fds);
    // SAFETY: `CMSG_SPACE` has no memory preconditions.
    let space = unsafe { libc::CMSG_SPACE(payload_bytes as u32) } as usize;
    let mut control = vec![0u8; space];
    let mut marker = [ACK];
    let mut iov = libc::iovec {
        iov_base: marker.as_mut_ptr().cast(),
        iov_len: marker.len(),
    };
    // SAFETY: a zeroed msghdr is valid; every pointer outlives `sendmsg`.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = control.len() as _;
    // SAFETY: `control` has room for one `SCM_RIGHTS` header with `fds.len()` descriptors.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(payload_bytes as u32) as _;
        std::ptr::copy_nonoverlapping(
            fds.as_ptr(),
            libc::CMSG_DATA(header).cast::<RawFd>(),
            fds.len(),
        );
    }
    loop {
        // SAFETY: `message` and its pointed-to buffers are valid for the call.
        let sent = unsafe { libc::sendmsg(stream.as_raw_fd(), &message, 0) };
        if sent < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(error).context("sendmsg handover descriptors");
        }
        ensure!(sent == 1, "Short sendmsg on handover descriptor batch");
        return Ok(());
    }
}

fn recv_batch(stream: &UnixStream, expected: usize) -> Result<Vec<OwnedFd>> {
    let payload_bytes = expected * std::mem::size_of::<RawFd>();
    // SAFETY: `CMSG_SPACE` has no memory preconditions.
    let space = unsafe { libc::CMSG_SPACE(payload_bytes as u32) } as usize;
    let mut control = vec![0u8; space];
    let mut marker = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: marker.as_mut_ptr().cast(),
        iov_len: marker.len(),
    };
    // SAFETY: a zeroed msghdr is valid; buffers outlive `recvmsg`.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = control.len() as _;
    #[cfg(target_os = "linux")]
    let flags = libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = 0;
    let read = loop {
        // SAFETY: `message` and its buffers are valid for the call.
        let read = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut message, flags) };
        if read < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(error).context("recvmsg handover descriptors");
        }
        break read;
    };
    ensure!(read == 1, "Unexpected EOF receiving handover descriptors");
    ensure!(
        message.msg_flags & libc::MSG_CTRUNC == 0,
        "Truncated handover control message"
    );
    // SAFETY: the kernel populated `message.msg_control` up to `message.msg_controllen`.
    let received = unsafe {
        let mut out = Vec::with_capacity(expected);
        let mut header = libc::CMSG_FIRSTHDR(&message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let data_len = ((*header).cmsg_len as usize)
                    .saturating_sub(libc::CMSG_DATA(header) as usize - header as usize);
                let count = data_len / std::mem::size_of::<RawFd>();
                let ptr = libc::CMSG_DATA(header).cast::<RawFd>();
                for index in 0..count {
                    let raw = std::ptr::read_unaligned(ptr.add(index));
                    #[cfg(not(target_os = "linux"))]
                    libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC);
                    out.push(OwnedFd::from_raw_fd(raw));
                }
            }
            header = libc::CMSG_NXTHDR(&message, header);
        }
        out
    };
    ensure!(
        received.len() == expected,
        "Expected {expected} handover descriptors, got {}",
        received.len()
    );
    Ok(received)
}

/// Binds a private `0600` Unix listener at `path`, removing any stale socket there.
pub fn bind_handover(path: &Path) -> Result<UnixListener> {
    if let Some(parent) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .with_context(|| format!("Make {}", parent.display()))?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        ensure!(
            meta.file_type().is_socket(),
            "{} is not a socket",
            path.display()
        );
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path).with_context(|| format!("Bind {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Connects to `path` if a handover listener is serving it, receives its
/// metadata and descriptors, and acknowledges receipt. Returns `Ok(None)` when
/// no handover socket is waiting.
pub fn connect_handover(path: &Path) -> Result<Option<(Vec<u8>, Vec<OwnedFd>)>> {
    let stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error).with_context(|| format!("Connect {}", path.display())),
    };
    let (_, uid) = crate::process::peer(&stream)?;
    ensure!(uid == crate::process::uid(), "Handover peer uid mismatch");
    let (meta, fds) = recv_fds(&stream)?;
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let mut writer = &stream;
    let _ = writer.write_all(&[ACK]);
    Ok(Some((meta, fds)))
}

fn inode(path: &Path) -> Option<(u64, u64)> {
    std::fs::symlink_metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

/// Waits up to `timeout` on `listener` for a new instance of the same user,
/// sends `meta` and `fds`, and removes `path` if it still points to `listener`.
/// Returns `true` if handed over.
pub fn serve_handover(
    listener: UnixListener,
    path: &Path,
    meta: &[u8],
    fds: &[RawFd],
    timeout: Duration,
    stop: Option<&AtomicBool>,
) -> Result<bool> {
    let bound_inode = inode(path);
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;
    let mut handed_over = false;
    let me = crate::process::uid();
    while Instant::now() < deadline && !stop.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        let mut pfd = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd.
        unsafe { libc::poll(&raw mut pfd, 1, remaining.as_millis() as i32) };
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                if !crate::process::peer(&stream).is_ok_and(|(_, uid)| uid == me) {
                    continue;
                }
                if send_fds(&stream, meta, fds).is_ok() {
                    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
                    let mut ack = [0u8; 1];
                    let _ = (&stream).read_exact(&mut ack);
                    handed_over = true;
                    break;
                }
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => {
                let _ = remove_if_same(path, bound_inode);
                return Err(error).context("Accept handover");
            }
        }
    }
    let _ = remove_if_same(path, bound_inode);
    Ok(handed_over)
}

fn remove_if_same(path: &Path, expected: Option<(u64, u64)>) -> std::io::Result<()> {
    if expected.is_some() && inode(path) == expected {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// Removes `path` only if its `(dev, ino)` matches `expected`.
pub fn remove_socket_if_inode(path: &Path, expected: Option<(u64, u64)>) {
    let _ = remove_if_same(path, expected);
}

/// Returns the `(dev, ino)` of `path` if it exists.
pub fn socket_inode(path: &Path) -> Option<(u64, u64)> {
    inode(path)
}

/// Spawns `vendetta proxy-handover` detached in its own session to hold `meta`
/// and `fds` at `socket_path` until a restarted process picks them up or
/// `timeout` expires. Returns once the holder has received all descriptors and
/// bound `socket_path`.
pub fn spawn_holder(
    socket_path: &Path,
    timeout: Duration,
    meta: &[u8],
    fds: &[RawFd],
) -> Result<()> {
    let (parent_end, child_end) = UnixStream::pair()?;
    let child_fd = child_end.as_raw_fd();
    let current = std::env::current_exe()?;
    let text = current.to_string_lossy();
    let executable = PathBuf::from(text.strip_suffix(" (deleted)").unwrap_or(&text));
    let mut command = vendetta_instance::command(&executable);
    command
        .arg("proxy-handover")
        .arg("--socket")
        .arg(socket_path)
        .arg("--fd")
        .arg(child_fd.to_string())
        .arg("--timeout-ms")
        .arg(timeout.as_millis().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    // SAFETY: pre_exec clears FD_CLOEXEC on `child_fd` (owned by `child_end`
    // in the parent across `spawn`) and moves the holder into its own session
    // so it survives the parent's exit and systemd process-mode restarts.
    unsafe {
        command.pre_exec(move || {
            let flags = libc::fcntl(child_fd, libc::F_GETFD);
            if flags < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::fcntl(child_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            let _ = libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn().context("Start handover holder")?;
    drop(child_end);
    let transfer = (|| -> Result<()> {
        send_fds(&parent_end, meta, fds)?;
        let _ = parent_end.set_read_timeout(Some(IO_TIMEOUT));
        let mut ack = [0u8; 1];
        (&parent_end)
            .read_exact(&mut ack)
            .context("Handover holder did not acknowledge")?;
        ensure!(ack[0] == ACK, "Unexpected handover holder ack");
        Ok(())
    })();
    if let Err(error) = transfer {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    // Reap would block on the holder, which outlives us; letting init reap it
    // or exiting right after spawn leaves no wait on the caller.
    std::mem::forget(child);
    Ok(())
}

static HOLDER_STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_holder_stop(_: i32) {
    HOLDER_STOP.store(true, Ordering::Release);
}

/// Entry point of `vendetta proxy-handover`: receives descriptors on `fd`,
/// binds `socket_path`, acknowledges to its parent, and serves them until
/// picked up, signaled, or `timeout` elapses.
pub fn run_holder(socket_path: &Path, fd: i32, timeout: Duration) -> Result<()> {
    // SAFETY: signal handler only stores to an atomic flag.
    unsafe {
        libc::signal(
            libc::SIGTERM,
            on_holder_stop as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            on_holder_stop as *const () as libc::sighandler_t,
        );
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    ensure!(fd >= 0, "Invalid handover descriptor");
    // SAFETY: `spawn_holder` cleared FD_CLOEXEC on this exact fd for this child.
    let stream = unsafe { UnixStream::from_raw_fd(fd) };
    let (meta, fds) = recv_fds(&stream)?;
    let listener = bind_handover(socket_path)?;
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    (&stream).write_all(&[ACK])?;
    drop(stream);
    let raw_fds: Vec<RawFd> = fds.iter().map(AsRawFd::as_raw_fd).collect();
    let _ = serve_handover(
        listener,
        socket_path,
        &meta,
        &raw_fds,
        timeout,
        Some(&HOLDER_STOP),
    )?;
    drop(fds);
    Ok(())
}

/// How long a handover socket waits for a restarted process by default.
pub fn grace() -> Duration {
    crate::deadline("HANDOVER", Duration::from_secs(15))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_and_recv_many_descriptors_across_batches() {
        let (left, right) = UnixStream::pair().unwrap();
        let count = BATCH * 2 + 7;
        let mut pipes = Vec::with_capacity(count);
        for _ in 0..count {
            pipes.push(std::io::pipe().unwrap());
        }
        let raw_readers: Vec<RawFd> = pipes.iter().map(|(r, _)| r.as_raw_fd()).collect();
        let meta = b"hello-handover-meta";
        let sender = std::thread::spawn(move || send_fds(&left, meta, &raw_readers).unwrap());
        let (got_meta, got_fds) = recv_fds(&right).unwrap();
        sender.join().unwrap();
        assert_eq!(got_meta, meta);
        assert_eq!(got_fds.len(), count);
        for ((orig_r, mut w), fd) in pipes.into_iter().zip(got_fds) {
            drop(orig_r);
            w.write_all(b"ok").unwrap();
            let mut buf = [0u8; 2];
            std::fs::File::from(fd).read_exact(&mut buf).unwrap();
            assert_eq!(&buf, b"ok");
        }
    }

    #[test]
    fn serve_and_connect_handover_transfers_listener_and_cleans_socket() {
        let dir = tempfile::tempdir().unwrap();
        let target_sock = dir.path().join("target.sock");
        let handover_sock = dir.path().join("handover.sock");
        let target_listener = UnixListener::bind(&target_sock).unwrap();
        let client = UnixStream::connect(&target_sock).unwrap();
        let handover_listener = bind_handover(&handover_sock).unwrap();
        let raw = [target_listener.as_raw_fd()];
        let serve_path = handover_sock.clone();
        let server = std::thread::spawn(move || {
            serve_handover(
                handover_listener,
                &serve_path,
                b"claude.sock",
                &raw,
                Duration::from_secs(5),
                None,
            )
            .unwrap()
        });
        // Wait until `serve_handover` is listening (bound already).
        let (meta, mut fds) = loop {
            if let Some(got) = connect_handover(&handover_sock).unwrap() {
                break got;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(server.join().unwrap());
        assert_eq!(meta, b"claude.sock");
        assert_eq!(fds.len(), 1);
        assert!(!handover_sock.exists());
        drop(target_listener);
        let adopted = UnixListener::from(fds.pop().unwrap());
        let (mut accepted, _) = adopted.accept().unwrap();
        (&client).write_all(b"ping").unwrap();
        let mut buf = [0u8; 4];
        accepted.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ping");
    }

    #[test]
    fn serve_handover_times_out_and_removes_socket() {
        let dir = tempfile::tempdir().unwrap();
        let handover_sock = dir.path().join("timeout.sock");
        let listener = bind_handover(&handover_sock).unwrap();
        assert!(handover_sock.exists());
        let handed = serve_handover(
            listener,
            &handover_sock,
            b"",
            &[],
            Duration::from_millis(50),
            None,
        )
        .unwrap();
        assert!(!handed);
        assert!(!handover_sock.exists());
        assert!(connect_handover(&handover_sock).unwrap().is_none());
    }
}
