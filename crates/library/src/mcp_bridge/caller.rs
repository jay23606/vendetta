//! Caller-token discovery and retry loop for the stdio MCP bridge.

use super::{CALLER, CALLER_RETRY_MAX, CALLER_WAIT, Shared};
use anyhow::Result;
use serde_json::json;
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// The line that names the agent to the gateway.
pub(super) fn caller_line(token: &str) -> Vec<u8> {
    let mut line = json!({"jsonrpc": "2.0", "method": CALLER,
        "params": {"token": token}})
    .to_string()
    .into_bytes();
    line.push(b'\n');
    line
}

/// This process's agent's caller token, from its worker.
pub(super) fn ask_worker() -> Result<String> {
    ask_at(&vendetta_protocol_rt::socket_path()?)
}

/// Asks the worker at `socket` for this process's agent's caller token.
pub(super) fn ask_at(socket: &Path) -> Result<String> {
    let client = vendetta_protocol_rt::Client::connect(socket, "mcp-bridge")?;
    let answer = client.call_timeout(
        vendetta_protocol::secrets::SECRET_CALLER,
        json!({}),
        CALLER_WAIT,
    )?;
    let token = answer["token"].as_str().unwrap_or_default();
    anyhow::ensure!(token.starts_with("vc1."), "No caller token");
    Ok(token.to_owned())
}

pub(super) fn next_caller_wait(wait: Duration, base: Duration, max: Duration) -> Duration {
    if wait.is_zero() {
        base
    } else {
        wait.saturating_mul(2).min(max)
    }
}

/// Clamps and caps caller retry backoff from a configured base duration.
pub(super) fn caller_retry_bounds(raw_base: Duration) -> (Duration, Duration) {
    let base = raw_base.max(Duration::from_millis(1));
    let max = base.saturating_mul(30).min(CALLER_RETRY_MAX).max(base);
    (base, max)
}

/// Sleeps for `duration`, returning `true` if stdin closed meanwhile.
pub(super) fn wait_or_closed(shared: &Shared, duration: Duration) -> bool {
    if duration.is_zero() {
        return shared.state.lock().unwrap().closed;
    }
    let mut state = shared.state.lock().unwrap();
    let deadline = Instant::now() + duration;
    while !state.closed {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        state = shared.changed.wait_timeout(state, left).unwrap().0;
    }
    state.closed
}

/// Keeps asking `ask` with bounded backoff whenever no confirmed token is held
/// (at startup or after the gateway refuses a stale token), until stdin closes.
/// `initial_delay` is zero in production (`VENDETTA_TEST_BRIDGE_CALLER_DELAY_MS`
/// in tests).
pub(super) fn name_caller(
    shared: &Shared,
    mut ask: impl FnMut() -> Result<String>,
    initial_delay: Duration,
    base: Duration,
    max: Duration,
) {
    let mut wait = initial_delay;
    let mut first = true;
    loop {
        {
            let mut state = shared.state.lock().unwrap();
            while state.caller.is_some() && !state.closed {
                state = shared.changed.wait(state).unwrap();
            }
            if state.closed {
                return;
            }
            if std::mem::take(&mut state.caller_wait_reset) {
                wait = base;
            }
        }
        if wait_or_closed(shared, wait) {
            return;
        }
        if std::mem::take(&mut first) {
            wait = Duration::ZERO;
        }
        match ask() {
            Ok(token) => {
                let mut state = shared.state.lock().unwrap();
                if state.closed {
                    return;
                }
                state.caller = Some(token);
                state.caller_asked = true;
                drop(state);
                shared.changed.notify_all();
                wait = next_caller_wait(wait, base, max);
            }
            Err(_) => {
                let mut state = shared.state.lock().unwrap();
                if state.closed {
                    return;
                }
                if !state.caller_asked {
                    state.caller_asked = true;
                    drop(state);
                    shared.changed.notify_all();
                }
                wait = next_caller_wait(wait, base, max);
            }
        }
    }
}
