//! The worker's side of gateways chained across the fleet
//! (plugins/tools/AGENTS.md): while joined, `coordinator/tools.sock`
//! carries each connection of this worker's tools plugin to another
//! gateway over the link, after its first line `{"to": PROVIDER}`; and a
//! pipe the coordinator opens to this worker's gateway is joined to its
//! tools plugin's `tools/provide.sock`, the coordinator's line
//! `{"from": CONSUMER}` first. Only bytes cross: no definition, token, or
//! skill passes through here but as the plugins' own MCP.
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

/// The link's target and socket a fleet pipe names: `tools:PROVIDER` and
/// `provide` from a worker; `tools` and `provide` from the coordinator.
pub const TARGET: &str = "tools";
pub const SOCKET: &str = "provide";
const MAX_HEADER: usize = 512;

/// Where this worker's tools plugin reaches other gateways.
pub fn socket() -> PathBuf {
    vendetta_protocol::state_directory().join("coordinator/tools.sock")
}

/// Where this worker's tools plugin takes the fleet's connections.
pub fn provide_socket() -> PathBuf {
    vendetta_protocol::state_directory().join("tools/provide.sock")
}

use vendetta_people::people::sharing::reported::valid_provider;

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
        Err(error) => eprintln!("Fleet tools: adopt: {error:#}"),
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
            Err(error) => eprintln!("Fleet tools: {error:#}"),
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
            .name("fleet tools".into())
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
        // This account's processes only: its tools plugin.
        if !vendetta_protocol::process::peer(&stream).is_ok_and(|(_, uid)| uid == me) {
            continue;
        }
        let spawned = vendetta_instance::Builder::new()
            .name("fleet tools connect".into())
            .spawn(move || {
                let provider = match header(&mut stream) {
                    Ok(header) => header["to"].as_str().unwrap_or_default().to_owned(),
                    Err(_) => return,
                };
                if !valid_provider(&provider) {
                    return;
                }
                let Some(link) = vendetta_base::link::link().filter(|link| !link.closed()) else {
                    return;
                };
                if let Err(error) = link.open_pipe(&format!("{TARGET}:{provider}"), SOCKET, stream)
                {
                    eprintln!("Fleet tools: to {provider}: {error:#}");
                }
            });
        if let Err(error) = spawned {
            eprintln!("Fleet tools: {error}");
        }
    }
    Some(listener)
}

/// The other gateways a picker here shows: each linked worker whose tools
/// plugin offers its own (`tools_offered`), and the coordinator's when it
/// runs one. Asked again at most every half minute.
pub fn providers() -> Vec<String> {
    vendetta_instance::instance_local! {
        static KNOWN: Mutex<Option<(std::time::Instant, Vec<String>)>> = Mutex::new(None);
    }
    let mut known = KNOWN.lock().unwrap();
    if let Some((at, providers)) = known.as_ref()
        && at.elapsed() < Duration::from_secs(30)
    {
        return providers.clone();
    }
    let mut providers = Vec::new();
    if let Some(link) = vendetta_base::link::link().filter(|link| !link.closed()) {
        for (_, name, result) in
            crate::worker::fleet::fleet(&link, "tools_offered", &serde_json::json!({}))
        {
            if result["offered"] == true && valid_provider(&name) {
                providers.push(name);
            }
        }
        if vendetta_base::proxies::told().is_some_and(|proxies| proxies.tools) {
            providers.push("coordinator".to_owned());
        }
    }
    providers.sort();
    *known = Some((std::time::Instant::now(), providers.clone()));
    providers
}
