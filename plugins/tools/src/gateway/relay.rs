//! A target's gateway socket is a relay: the worker's plugin takes each
//! session of the target's `vendetta mcp-bridge`, opens a connection to the
//! gateway on the coordinator (`provide.sock`, through the link; directly on
//! a host with none), names the target and what it may use on a first frame,
//! and passes MCP lines both ways. Nothing else crosses: the bridge's caller
//! token goes on only after the worker confirmed it names a live agent of
//! that target.
//!
//! The first frame is `{"relay": {"target": ID, "allow": "all" | [NAMES],
//! "skip": [NAMES]}}`, `NAMES` as `mcp:NAME` and `tool:SERVER/TOOL`.

use super::{Allow, Gateway, session, session::CALLER};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    sync::Arc,
    thread,
};
use vendetta_library::wire::write_frame;

/// The longest target id a relay names.
const MAX_TARGET: usize = 128;
/// The largest line either way.
const MAX_LINE: u64 = super::http::MAX_LINE as u64;

/// The gateway's end: serves one relay from worker `from` whose first frame
/// said `relay`, the rest of `reader` being MCP lines.
pub fn serve(
    gateway: &Arc<Gateway>,
    from: &str,
    relay: &Value,
    stream: UnixStream,
    reader: BufReader<UnixStream>,
) -> Result<()> {
    let target = relay["target"].as_str().unwrap_or_default();
    ensure!(
        !target.is_empty() && target.len() <= MAX_TARGET,
        "A relay names its target"
    );
    stream.set_read_timeout(None)?;
    let id = format!("{from}/{target}");
    let allow = Allow::of(relay);
    let gate = gateway.relay_gate(&id, allow.clone());
    gate.set_view(gateway.view(&id, &allow));
    session::serve(stream, reader, gate, gateway.clone())
}

/// What a target's relay says: its id, and what it may use.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub id: String,
    pub allow: Vec<String>,
    /// All of the library but `skip`, for the owner's own agents.
    pub all: bool,
    pub skip: Vec<String>,
}

impl Target {
    fn first(&self) -> Value {
        json!({"relay": {
            "target": self.id,
            "allow": if self.all { json!("all") } else { json!(self.allow) },
            "skip": self.skip,
        }})
    }
}

/// The worker's end: connects `upstream` (the gateway), names `target`, and
/// passes lines between `bridge` and it until either ends. `confirm` says
/// whether a caller token names a live agent of the target.
pub fn pass(
    bridge: UnixStream,
    mut upstream: UnixStream,
    target: &Target,
    confirm: &(dyn Fn(&str) -> bool + Sync),
) -> Result<()> {
    write_frame(&mut upstream, &target.first(), &[])?;
    let mut back = upstream.try_clone()?;
    let mut forward = bridge.try_clone()?;
    let upstream_end = upstream.try_clone()?;
    let bridge_end = bridge.try_clone()?;
    // The gateway's lines go to the bridge as they are.
    let copier = thread::spawn(move || {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            match back.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if forward.write_all(&buffer[..read]).is_err() || forward.flush().is_err() {
                        break;
                    }
                }
            }
        }
        let _ = forward.shutdown(std::net::Shutdown::Both);
        let _ = back.shutdown(std::net::Shutdown::Both);
    });
    // The bridge's lines are read whole: its caller token is checked.
    let mut reader = BufReader::new(bridge);
    let mut line = Vec::new();
    let result = (|| -> Result<()> {
        loop {
            line.clear();
            let read = (&mut reader)
                .take(MAX_LINE + 1)
                .read_until(b'\n', &mut line)?;
            if read == 0 {
                return Ok(());
            }
            ensure!(line.len() as u64 <= MAX_LINE, "A message over 4 MiB");
            if line
                .windows(CALLER.len())
                .any(|window| window == CALLER.as_bytes())
                && let Ok(message) = serde_json::from_slice::<Value>(&line)
                && message["method"] == CALLER
            {
                let token = message["params"]["token"].as_str().unwrap_or_default();
                if token.len() > 1024 || !confirm(token) {
                    eprintln!(
                        "vendetta-tools: {}: a session's caller token names no running agent of it; \
                         its calls go without one",
                        target.id
                    );
                    continue;
                }
            }
            upstream.write_all(&line)?;
            upstream.flush()?;
        }
    })();
    let _ = upstream_end.shutdown(std::net::Shutdown::Both);
    let _ = bridge_end.shutdown(std::net::Shutdown::Both);
    let _ = copier.join();
    result
}
