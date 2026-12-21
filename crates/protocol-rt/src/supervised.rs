//! What a process the worker supervises hears from it: its control socket,
//! and the signals that end it.
use crate::{Client, Heartbeat};
use anyhow::{Context, Result};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use vendetta_protocol::SOCKET_ENV;

pub const HANDOVER_ACK_ENV: &str = "VENDETTA_HANDOVER_ACK";

static TERMINATE: AtomicBool = AtomicBool::new(false);
static STANDBY: AtomicBool = AtomicBool::new(false);

extern "C" fn on_terminate(_: i32) {
    TERMINATE.store(true, Ordering::Release);
}

/// Whether the worker asked this plugin to end: SIGTERM, or its stdin closed.
pub fn terminating() -> bool {
    TERMINATE.load(Ordering::Acquire)
}

/// Whether the supervisor asked this plugin to stand down without a replacement
/// starting (for example, `elsewhere` or `enabled = false`).
pub fn terminating_standby() -> bool {
    STANDBY.load(Ordering::Acquire)
}

/// Clears the termination flag so a second signal can interrupt a draining loop.
pub fn reset_termination() {
    TERMINATE.store(false, Ordering::Release);
}

/// Exposes the termination atomic flag for poll/handover loops that must stop
/// on a second `SIGTERM`.
pub fn terminating_flag() -> &'static AtomicBool {
    &TERMINATE
}

/// Notifies the supervisor that this plugin has stopped accepting and is ready
/// to hand over its listeners while draining in-flight requests.
pub fn handover_ack() {
    let Some(path) = vendetta_instance::var_os(HANDOVER_ACK_ENV) else {
        return;
    };
    if let Ok(mut stream) = UnixStream::connect(PathBuf::from(path)) {
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let _ = stream.write_all(&[1]);
    }
}

impl Heartbeat {
    /// A turn of a supervised main loop: false once the worker asks the
    /// process to end; otherwise beats, and fails once the control
    /// connection closed, so the supervisor restarts it.
    pub fn running(&self, client: &Client) -> Result<bool> {
        if terminating() {
            return Ok(false);
        }
        self.beat();
        anyhow::ensure!(!client.closed(), "Control connection closed");
        Ok(true)
    }
}

/// Watch for the worker's SIGTERM and for its stdin pipe reaching end of file.
pub fn watch_termination() -> Result<()> {
    // SAFETY: the handler only stores to an atomic flag.
    unsafe {
        unsafe extern "C" {
            fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
        }
        signal(15, on_terminate);
    }
    vendetta_instance::Builder::new()
        .name("supervisor-pipe".into())
        .spawn(|| {
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 64];
            let mut seen = Vec::new();
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if seen.len() < 64 {
                            let take = (64 - seen.len()).min(read);
                            seen.extend_from_slice(&buf[..take]);
                            if seen.windows(7).any(|w| w == b"standby") {
                                STANDBY.store(true, Ordering::Release);
                            }
                        }
                    }
                }
            }
            TERMINATE.store(true, Ordering::Release);
        })?;
    Ok(())
}

/// The control socket the worker passed to this plugin.
pub fn control_socket() -> Result<PathBuf> {
    vendetta_instance::var_os(SOCKET_ENV)
        .map(PathBuf::from)
        .with_context(|| format!("{SOCKET_ENV} is not set; this plugin is started by the worker"))
}

/// Runs `run` as a binary's `main`: an error is printed after `label` and
/// exits with status 1.
pub fn run_main(label: &str, run: impl FnOnce() -> Result<()>) {
    if let Err(error) = run() {
        eprintln!("{label}: {error:#}");
        std::process::exit(1);
    }
}

/// Exit on any panic and watch for the worker ending this plugin.
pub fn supervise() -> Result<()> {
    crate::exit_on_panic();
    watch_termination()
}

/// A plugin another worker serves for this one: reported unavailable, it
/// says why in `notice` and idles until the worker ends it.
pub fn idle(client: &Client, heartbeat: &Heartbeat, notice: &str) -> Result<()> {
    client.call("report_health", serde_json::json!({"state": "unavailable"}))?;
    eprintln!("{notice}");
    while !terminating() && !client.closed() {
        heartbeat.beat();
        thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}
