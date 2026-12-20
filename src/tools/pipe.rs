//! The worker's side of the library's pipe (docs/skills-and-tools.md): while
//! joined, `coordinator/tools.sock` carries each connection of this worker's
//! tools plugin to the coordinator's over the link, after its first line
//! `{"to": "coordinator"}`, and [`library`] opens the owner's pipe for the
//! worker's own calls. Only bytes cross; the coordinator writes who is
//! calling before them.
use anyhow::{Context, Result, ensure};
use std::{
    io::{ErrorKind, Read},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// The link's target a pipe to the coordinator's tools plugin names, and its
/// two sockets: `provide` (the plugin's, which only this worker's tools
/// plugin reaches) and `library` (the owner's, opened by this worker alone).
const TARGET: &str = "tools:coordinator";
const PROVIDE: &str = "provide";
const LIBRARY: &str = "library";
const MAX_HEADER: usize = 512;

/// Where this worker's tools plugin reaches other gateways.
pub fn socket() -> PathBuf {
    vendetta_protocol::state_directory().join("coordinator/tools.sock")
}

/// Where this worker's tools plugin takes the owner's library calls.
pub fn library_socket() -> PathBuf {
    vendetta_protocol::state_directory().join("tools/library.sock")
}

/// A stream to the coordinator's library, for a call the owner decided on
/// this worker: over the link when joined, else to this worker's own plugin.
/// The coordinator's library speaks after its `{"from": …}` line, which the
/// link's end writes for it; here it is written for the plugin's.
pub fn library() -> Result<UnixStream> {
    use std::io::Write;
    if vendetta_base::enrollment::enrolled() {
        let link = vendetta_base::link::link()
            .filter(|link| !link.closed())
            .context("The coordinator is not reachable")?;
        let (near, far) = UnixStream::pair()?;
        link.open_pipe(TARGET, LIBRARY, far)?;
        return Ok(near);
    }
    let mut stream = UnixStream::connect(library_socket())
        .context("The tools plugin is not running: add [plugins.tools] and restart the worker")?;
    stream.write_all(b"{\"from\":\"local\"}\n")?;
    Ok(stream)
}

struct Listening {
    stop: Arc<AtomicBool>,
    wake: Option<UnixStream>,
    thread: Option<thread::JoinHandle<Option<UnixListener>>>,
}

vendetta_instance::instance_local! {
    static SERVED: Mutex<Option<Listening>> = Mutex::new(None);
}
vendetta_instance::instance_local! {
    static STOP_SERVING: AtomicBool = AtomicBool::new(false);
}

/// Adopts an existing `coordinator/tools.sock` listener across a worker restart.
pub fn adopt(listener: UnixListener) {
    if STOP_SERVING.load(Ordering::Acquire) {
        return;
    }
    let mut served = SERVED.lock().unwrap();
    if served.is_some() {
        return;
    }
    match spawn_accept(listener) {
        Ok(listening) => *served = Some(listening),
        Err(error) => eprintln!("Tools: adopt: {error:#}"),
    }
}

/// Stops accepting on `coordinator/tools.sock` and returns the open listener
/// without removing the socket file, for handover across a worker restart.
pub fn stop_for_handover() -> Option<UnixListener> {
    STOP_SERVING.store(true, Ordering::Release);
    let mut listening = SERVED.lock().unwrap().take()?;
    listening.stop.store(true, Ordering::Release);
    drop(listening.wake.take());
    listening
        .thread
        .take()
        .and_then(|thread| thread.join().ok().flatten())
}

/// Serves `coordinator/tools.sock` while this worker is joined, and takes it
/// away once not. Called on each pass of the link's thread.
pub fn sync() {
    if STOP_SERVING.load(Ordering::Acquire) {
        return;
    }
    let joined = vendetta_base::enrollment::enrolled();
    let mut served = SERVED.lock().unwrap();
    match (joined, served.is_some()) {
        (true, false) => match bind() {
            Ok(listening) => *served = Some(listening),
            Err(error) => eprintln!("Tools: {error:#}"),
        },
        (false, true) => {
            if let Some(mut listening) = served.take() {
                listening.stop.store(true, Ordering::Release);
                drop(listening.wake.take());
                if let Some(thread) = listening.thread.take() {
                    let _ = thread.join();
                }
                let _ = std::fs::remove_file(socket());
            }
        }
        _ => {}
    }
}

fn spawn_accept(listener: UnixListener) -> Result<Listening> {
    listener.set_nonblocking(true)?;
    let (wake_r, wake_w) = UnixStream::pair().context("Create fleet tools wakeup")?;
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let stop = stop.clone();
        vendetta_instance::Builder::new()
            .name("tools pipe".into())
            .spawn(move || accept(listener, &wake_r, &stop))
            .context("Start the fleet tools' thread")?
    };
    Ok(Listening {
        stop,
        wake: Some(wake_w),
        thread: Some(thread),
    })
}

fn bind() -> Result<Listening> {
    let path = socket();
    let parent = path.parent().context("A socket has a folder")?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    if let Ok(metadata) = std::fs::symlink_metadata(&path) {
        ensure!(
            metadata.file_type().is_socket(),
            "{} is not a socket",
            path.display()
        );
        std::fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path).with_context(|| format!("Bind {}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    spawn_accept(listener)
}

/// One line of at most [`MAX_HEADER`] bytes, read a byte at a time.
fn header(stream: &mut UnixStream) -> Result<serde_json::Value> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        ensure!(stream.read(&mut byte)? == 1, "The connection ended early");
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
        ensure!(line.len() <= MAX_HEADER, "The first line is too long");
    }
    stream.set_read_timeout(None)?;
    Ok(serde_json::from_slice(&line)?)
}

/// Carries each connection to the provider it names over the link, or
/// ends it while there is none.
fn accept(listener: UnixListener, wake: &UnixStream, stop: &AtomicBool) -> Option<UnixListener> {
    // SAFETY: getuid has no failure mode.
    let me = unsafe { libc::getuid() };
    let listen_fd = listener.as_raw_fd();
    let wake_fd = wake.as_raw_fd();
    while !stop.load(Ordering::Acquire) {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                stream
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                let mut fds = [
                    libc::pollfd {
                        fd: listen_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: wake_fd,
                        events: libc::POLLIN,
                        revents: 0,
                    },
                ];
                // SAFETY: two valid pollfds.
                unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
                continue;
            }
            Err(_) => {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        // This worker's tools plugin only, a child of this process: no other
        // process of the account, an agent included, reaches the coordinator's.
        let ours = vendetta_protocol::process::peer(&stream).is_ok_and(|(pid, uid)| {
            uid == me
                && vendetta_protocol::process::info(pid)
                    .is_some_and(|(parent, _)| parent == std::process::id())
        });
        if !ours {
            continue;
        }
        let spawned = vendetta_instance::Builder::new()
            .name("tools connect".into())
            .spawn(move || {
                // The one thing a process of this account may ask for here.
                match header(&mut stream) {
                    Ok(header) if header["to"] == "coordinator" => {}
                    _ => return,
                }
                let Some(link) = vendetta_base::link::link().filter(|link| !link.closed()) else {
                    return;
                };
                if let Err(error) = link.open_pipe(TARGET, PROVIDE, stream) {
                    eprintln!("Tools: to the coordinator: {error:#}");
                }
            });
        if let Err(error) = spawned {
            eprintln!("Tools: {error}");
        }
    }
    Some(listener)
}
