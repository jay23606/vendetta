//! Gateway connection loop, handshake replay, and response relay for the stdio MCP bridge.

use super::{
    REPLAY, RETRY, Server, Shared, answer_alone_locked,
    caller::{caller_line, wait_or_closed},
    key, read_line,
};
use serde_json::{Value, json};
use std::{
    io::{BufReader, Cursor, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use vendetta_protocol_rt::bounded::{self, Within};

/// Replays `initialize` on a new gateway connection under `deadline`, reading
/// lines until its `REPLAY` result arrives. Error replies fail the replay.
/// Returns the server's capabilities and any unread bytes buffered behind it.
fn replay_initialize(
    stream: &UnixStream,
    mut initialize: Value,
    deadline: Instant,
) -> Option<(Value, Vec<u8>)> {
    initialize["id"] = json!(REPLAY);
    let mut line = initialize.to_string();
    line.push('\n');
    Within::new(stream, deadline)
        .write_all(line.as_bytes())
        .ok()?;
    let mut reader = BufReader::new(Within::new(stream, deadline));
    let mut answer = Vec::new();
    while let Ok(true) = read_line(&mut reader, &mut answer) {
        let value = serde_json::from_slice::<Value>(&answer).unwrap_or_default();
        if value["id"] == REPLAY {
            let result = value.get("result").filter(|r| !r.is_null())?;
            if value.get("error").is_some_and(|e| !e.is_null()) {
                return None;
            }
            let capabilities = result.get("capabilities").cloned().unwrap_or(Value::Null);
            return Some((capabilities, reader.buffer().to_vec()));
        }
    }
    None
}

/// Connects to the Unix socket at `path` by `deadline`, stopping immediately
/// if stdin closes (`state.closed`).
fn connect_or_closed(
    shared: &Shared,
    path: &Path,
    deadline: Instant,
) -> std::io::Result<UnixStream> {
    loop {
        if shared.state.lock().unwrap().closed {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "stdin closed",
            ));
        }
        bounded::remaining(deadline)?;
        if let Some(stream) = bounded::try_connect(path)? {
            stream.set_nonblocking(false)?;
            return Ok(stream);
        }
        let left = bounded::remaining(deadline)?.min(bounded::CONNECT_AGAIN);
        if wait_or_closed(shared, left) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "stdin closed",
            ));
        }
    }
}

/// Marks the server gone once `missing_since` has elapsed past `gone_after`,
/// notifying a previously initialized session to clear stale tools. Never emits
/// after stdin closed.
pub(super) fn mark_gone_if_elapsed(
    shared: &Shared,
    missing_since: Instant,
    gone_after: Duration,
    ever: bool,
) {
    if missing_since.elapsed() < gone_after {
        return;
    }
    let notify = {
        let mut state = shared.state.lock().unwrap();
        if state.closed || state.gone {
            return;
        }
        state.gone = true;
        (ever && state.client_initialized).then(|| state.capabilities.clone())
    };
    shared.changed.notify_all();
    if let Some(capabilities) = notify {
        shared.list_changed(&capabilities);
    }
}

/// Drops a caller token that the gateway refused (silent close or failed
/// handshake) so `name_caller` fetches a fresh one with backoff.
fn drop_refused_token(shared: &Shared, token: &str) {
    let mut state = shared.state.lock().unwrap();
    if state.caller.as_deref() == Some(token) {
        state.caller = None;
        state.caller_asked = true;
    }
    drop(state);
    shared.changed.notify_all();
}

/// Keeps a connection to the server: on each, replays the handshake when the
/// client is already initialized, then relays what the server says until it ends.
pub(super) fn connector(
    shared: Arc<Shared>,
    socket: PathBuf,
    gone_after: Duration,
    io_wait: Duration,
) {
    let mut ever = false;
    let mut missing_since: Option<Instant> = None;
    loop {
        // The gateway takes a connection only from an agent its worker
        // confirms: the caller token is the first line, before any MCP. Wait
        // until a token is available (or stdin closes), waking at `gone_after`
        // if a previously live session is still missing.
        let token = {
            let mut state = shared.state.lock().unwrap();
            loop {
                if state.closed {
                    return;
                }
                if let Some(token) = state.caller.clone() {
                    break token;
                }
                if let Some(since) = missing_since
                    && !state.gone
                {
                    let deadline = since + gone_after;
                    if let Some(left) = deadline.checked_duration_since(Instant::now()) {
                        state = shared.changed.wait_timeout(state, left).unwrap().0;
                    } else {
                        drop(state);
                        mark_gone_if_elapsed(&shared, since, gone_after, ever);
                        state = shared.state.lock().unwrap();
                    }
                } else {
                    state = shared.changed.wait(state).unwrap();
                }
            }
        };
        let since = *missing_since.get_or_insert_with(Instant::now);

        let stream = match connect_or_closed(&shared, &socket, Instant::now() + io_wait) {
            Ok(stream) => stream,
            Err(_) => {
                if shared.state.lock().unwrap().closed {
                    return;
                }
                mark_gone_if_elapsed(&shared, since, gone_after, ever);
                let pause = if shared.state.lock().unwrap().gone {
                    RETRY * 8
                } else {
                    RETRY
                };
                if wait_or_closed(&shared, pause) {
                    return;
                }
                continue;
            }
        };
        let Ok(server) = Server::new(&stream, token.clone()) else {
            if wait_or_closed(&shared, RETRY) {
                return;
            }
            continue;
        };
        if let Ok(end) = stream.try_clone() {
            let mut state = shared.state.lock().unwrap();
            if state.closed {
                return;
            }
            state.connecting = Some(end);
        }

        if Within::new(&stream, Instant::now() + io_wait)
            .write_all(&caller_line(&token))
            .is_err()
        {
            let closed = {
                let mut state = shared.state.lock().unwrap();
                state.connecting = None;
                state.closed
            };
            if closed {
                return;
            }
            drop_refused_token(&shared, &token);
            mark_gone_if_elapsed(&shared, since, gone_after, ever);
            continue;
        }

        let mut heard = false;
        let mut replayed_initialize = false;
        let mut sent_initialized = false;
        let mut replayed_capabilities: Option<Value> = None;
        let mut leftover = Vec::new();

        // Publish `state.server` atomically once any required `initialize`
        // replay and `notifications/initialized` write have completed outside
        // the `state` lock.
        let published = loop {
            let action = {
                let mut state = shared.state.lock().unwrap();
                if state.closed {
                    state.connecting = None;
                    return;
                }
                if state.client_initialized && !replayed_initialize {
                    state.initialize.clone().map(PublishAction::Replay)
                } else if replayed_initialize
                    && !sent_initialized
                    && let Some(initialized) = state.initialized.clone()
                {
                    Some(PublishAction::Initialized(initialized))
                } else {
                    if let Some(capabilities) = replayed_capabilities.take() {
                        state.capabilities = capabilities;
                    }
                    if sent_initialized {
                        server.sent_initialized.store(true, Ordering::Release);
                    }
                    state.connecting = None;
                    state.server = Some(server.clone());
                    state.gone = false;
                    let capabilities = state.capabilities.clone();
                    break Some(capabilities);
                }
            };
            match action {
                Some(PublishAction::Replay(initialize)) => {
                    match replay_initialize(&stream, initialize, Instant::now() + io_wait) {
                        Some((capabilities, extra)) => {
                            replayed_capabilities = Some(capabilities);
                            leftover = extra;
                            replayed_initialize = true;
                            heard = true;
                            server.heard.store(true, Ordering::Release);
                            ever = true;
                            shared.state.lock().unwrap().caller_wait_reset = true;
                        }
                        None => {
                            shared.state.lock().unwrap().connecting = None;
                            break None;
                        }
                    }
                }
                Some(PublishAction::Initialized(initialized)) => {
                    let mut line = initialized.to_string();
                    line.push('\n');
                    if Within::new(&stream, Instant::now() + io_wait)
                        .write_all(line.as_bytes())
                        .is_err()
                    {
                        shared.state.lock().unwrap().connecting = None;
                        break None;
                    }
                    sent_initialized = true;
                }
                None => {
                    // `client_initialized` without a saved `initialize` cannot
                    // happen in normal flow; treat as already replayed so we
                    // do not loop.
                    replayed_initialize = true;
                }
            }
        };
        let Some(capabilities) = published else {
            if shared.state.lock().unwrap().closed {
                return;
            }
            if !heard {
                drop_refused_token(&shared, &token);
            }
            mark_gone_if_elapsed(&shared, since, gone_after, ever);
            continue;
        };
        shared.changed.notify_all();
        if replayed_initialize {
            shared.list_changed(&capabilities);
        }

        let mut reader = BufReader::new(Cursor::new(leftover).chain(stream));
        let mut line = Vec::new();
        while let Ok(true) = read_line(&mut reader, &mut line) {
            if !heard {
                heard = true;
                server.heard.store(true, Ordering::Release);
                ever = true;
                shared.state.lock().unwrap().caller_wait_reset = true;
            }
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            shared.emit(&message);
            if !message["id"].is_null() && message.get("method").is_none() {
                let mut state = shared.state.lock().unwrap();
                let removed = state.in_flight.remove(&key(&message["id"]));
                let empty = state.in_flight.is_empty();
                if let Some(request) = &removed
                    && request["method"] == "initialize"
                    && message.get("result").is_some_and(|r| !r.is_null())
                    && message.get("error").is_none_or(Value::is_null)
                {
                    state.client_initialized = true;
                }
                if state.capabilities.is_null()
                    && let Some(capabilities) = message["result"].get("capabilities")
                {
                    state.capabilities = capabilities.clone();
                }
                drop(state);
                if empty {
                    shared.changed.notify_all();
                }
            }
        }

        let closed = shared.state.lock().unwrap().closed;
        if closed {
            return;
        }
        // Only a connection that actually served something starts a fresh gone
        // window; a silent close keeps counting toward `gone_after`.
        if heard {
            missing_since = Some(Instant::now());
        }
        let mut errors_to_emit = Vec::new();
        {
            let mut state = shared.state.lock().unwrap();
            if state
                .server
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &server))
            {
                state.server = None;
            }
            if !heard && state.caller.as_deref() == Some(token.as_str()) {
                state.caller = None;
                state.caller_asked = true;
            }
            let lost = std::mem::take(&mut state.in_flight);
            for request in lost.into_values() {
                // Never turn a first `initialize` into a fatal error on a
                // refused/dropped connection: answer as `vendetta-bridge` so
                // the client starts and recovers via `list_changed`.
                if (request["method"] == "initialize" && !state.client_initialized) || !heard {
                    answer_alone_locked(&shared, &mut state, &request);
                } else {
                    errors_to_emit.push(request["id"].clone());
                }
            }
        }
        shared.changed.notify_all();
        for id in errors_to_emit {
            shared.error(
                &id,
                "The server changed while this ran; it was not sent again",
            );
        }
        if !heard {
            mark_gone_if_elapsed(&shared, since, gone_after, ever);
        }
    }
}

enum PublishAction {
    Replay(Value),
    Initialized(Value),
}
