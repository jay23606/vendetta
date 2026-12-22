//! `vendetta mcp-bridge SOCKET` (its code here, run by the `vendetta` binary
//! every sandbox carries): the MCP server a harness starts from its target's
//! `.mcp.json`. It relays JSON-RPC lines between the harness (stdio) and the
//! target's socket (`SOCKET`), which the tools plugin relays to the gateway.
//!
//! A change to what the target gets ends its connection: the bridge connects
//! again, replays the harness's `initialize`, and tells it its tools changed
//! (`notifications/tools/list_changed`), so the session lists them again
//! without a restart. Calls in flight then get an error and are never sent
//! again. While the server is gone (no longer the target's), lists are empty and
//! calls are refused, until it comes back.
//!
//! It names the agent it runs under to the gateway on each connection with
//! that agent's caller token (`secret_caller` from its own worker; in a
//! sandbox the host signs it), which the gateway has the worker check before
//! a call carries it ([`CALLER`]). While the worker has not
//! confirmed an agent yet (or after the gateway refuses a stale token), the
//! bridge answers lists empty and refuses calls at once, keeps asking in the
//! background with a bounded backoff, and once a valid token arrives connects,
//! replays `initialize`, and sends `notifications/tools/list_changed`.

mod caller;
mod connector;
#[cfg(test)]
mod tests;

#[cfg(test)]
use caller::{ask_at, caller_retry_bounds, name_caller, next_caller_wait};
use caller::{caller_retry_bounds as retry_bounds, name_caller as run_caller};
use connector::connector;
#[cfg(test)]
use connector::mark_gone_if_elapsed;

use anyhow::Result;
use serde_json::{Value, json};
#[cfg(test)]
use std::path::PathBuf;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::Path,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use vendetta_protocol_rt::bounded::Within;

const MAX_LINE: usize = 4 * 1024 * 1024;
/// One bounded wait per bridge process for the first request (`VENDETTA_TEST_BRIDGE_FIRST_MS`
/// in a test): covers the first `secret_caller` answer and, if a token comes back, the
/// gateway connect and handshake together. No later request waits.
const FIRST_WAIT: Duration = Duration::from_secs(2);
/// How long the gateway socket may be missing or refusing before a previously live
/// session is marked gone and emits `list_changed` (`VENDETTA_TEST_BRIDGE_GONE_MS` in a test).
const GONE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(250);
const REPLAY: &str = "vendetta-bridge-initialize";
/// How long the worker has to give the caller token: in a sandbox, its host signs it.
const CALLER_WAIT: Duration = Duration::from_secs(30);
/// Wait before asking the worker again for a caller token (`VENDETTA_TEST_BRIDGE_CALLER_MS`),
/// doubling up to [`CALLER_RETRY_MAX`].
const CALLER_RETRY: Duration = Duration::from_secs(1);
const CALLER_RETRY_MAX: Duration = Duration::from_secs(30);
/// Bounded deadline for a gateway connect, handshake replay, or write
/// (`VENDETTA_TEST_BRIDGE_IO_MS` in a test).
const IO_WAIT: Duration = Duration::from_secs(10);

/// One live connection to the gateway socket. Writes lock `writer` outside
/// `State` under a bounded deadline; `end` shuts the socket down without
/// waiting on a blocked writer.
struct Server {
    writer: Mutex<UnixStream>,
    end: UnixStream,
    /// Whether `notifications/initialized` has already been sent on this socket.
    sent_initialized: AtomicBool,
    /// Whether the gateway has sent at least one line on this connection.
    heard: AtomicBool,
    /// The caller token sent on this connection, so a write failure before
    /// `heard` can drop the refused token immediately.
    token: String,
}

impl Server {
    fn new(stream: &UnixStream, token: String) -> std::io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            writer: Mutex::new(stream.try_clone()?),
            end: stream.try_clone()?,
            sent_initialized: AtomicBool::new(false),
            heard: AtomicBool::new(false),
            token,
        }))
    }

    fn write_bounded(&self, bytes: &[u8], wait: Duration) -> std::io::Result<()> {
        let writer = self.writer.lock().unwrap();
        Within::new(&*writer, Instant::now() + wait).write_all(bytes)
    }

    fn shutdown(&self) {
        let _ = self.end.shutdown(Shutdown::Both);
    }
}

#[derive(Default)]
struct State {
    /// The live connection's writer.
    server: Option<Arc<Server>>,
    /// A connection currently in handshake replay, shut down if stdin closes.
    connecting: Option<UnixStream>,
    /// Claude's `initialize` and `initialized`, replayed on each new connection.
    initialize: Option<Value>,
    initialized: Option<Value>,
    /// Requests sent to the server and not yet answered: each by id, with
    /// the request.
    in_flight: BTreeMap<String, Value>,
    /// What the server said it can do, from its first `initialize` answer.
    capabilities: Value,
    /// The client already received an `initialize` result (either from the
    /// bridge or from a prior gateway connection), so later gateway
    /// connections must replay `initialize` and may emit `list_changed`.
    client_initialized: bool,
    /// Ever connected, and gone now.
    gone: bool,
    /// The calling agent's caller token, once its worker gave it.
    caller: Option<String>,
    /// At least one `secret_caller` attempt returned: while `caller` is `None`,
    /// requests answer at once while background retries continue.
    caller_asked: bool,
    /// The gateway accepted the last token: reset caller retry backoff to base
    /// if a later reconnect's token is refused.
    caller_wait_reset: bool,
    /// Stdin closed: background threads stop retrying.
    closed: bool,
}

impl State {
    /// An attempt returned no token yet: requests do not wait on background retries.
    fn no_token(&self) -> bool {
        self.caller_asked && self.caller.is_none()
    }
}

/// What a call is told before the worker confirms this bridge's agent.
const UNCONFIRMED: &str = "Vendetta hasn't confirmed this agent yet; the tools appear when it does";

/// The notification a target's bridge names its agent with: `{token}`, the
/// agent's `secret_caller` token.
pub const CALLER: &str = "notifications/vendetta/caller";

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    out: Mutex<Box<dyn Write + Send>>,
}

impl Shared {
    fn emit(&self, message: &Value) {
        let mut line = message.to_string();
        line.push('\n');
        let mut out = self.out.lock().unwrap();
        let _ = out.write_all(line.as_bytes());
        let _ = out.flush();
    }

    fn error(&self, id: &Value, message: &str) {
        self.emit(
            &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": message}}),
        );
    }

    /// Tells Claude to list again what the server offers.
    fn list_changed(&self, capabilities: &Value) {
        self.emit(&json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
        for kind in ["prompts", "resources"] {
            if capabilities.get(kind).is_some() {
                self.emit(&json!({"jsonrpc": "2.0", "method": format!("notifications/{kind}/list_changed")}));
            }
        }
    }
}

fn key(id: &Value) -> String {
    id.to_string()
}

/// Answers a request while the server is not there, holding `state` so no
/// concurrent reconnect's `list_changed` overtakes this reply on stdout.
fn answer_alone_locked(shared: &Shared, state: &mut State, message: &Value) {
    let id = &message["id"];
    if id.is_null() {
        return;
    }
    let result = match message["method"].as_str().unwrap_or("") {
        "initialize" => {
            state.client_initialized = true;
            json!({
                "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "vendetta-bridge", "version": env!("CARGO_PKG_VERSION")},
            })
        }
        "tools/list" => json!({"tools": []}),
        "prompts/list" => json!({"prompts": []}),
        "resources/list" => json!({"resources": []}),
        "resources/templates/list" => json!({"resourceTemplates": []}),
        "ping" => json!({}),
        _ => {
            shared.error(
                id,
                if state.caller.is_none() {
                    UNCONFIRMED
                } else {
                    "This server is not shared with you now; it may be back once the admin shares it again"
                },
            );
            return;
        }
    };
    shared.emit(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn read_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> std::io::Result<bool> {
    line.clear();
    let read = reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', line)?;
    if line.len() > MAX_LINE {
        return Err(std::io::Error::other("A message over 4 MiB"));
    }
    Ok(read > 0)
}

/// Relays Claude's stdio to the shared server at `socket`.
pub fn run(socket: &Path) -> Result<()> {
    let first_wait = vendetta_protocol::deadline("BRIDGE_FIRST", FIRST_WAIT);
    let gone_after = vendetta_protocol::deadline("BRIDGE_GONE", GONE);
    let initial_caller_delay = vendetta_protocol::deadline("BRIDGE_CALLER_DELAY", Duration::ZERO);
    let (base, max) = retry_bounds(vendetta_protocol::deadline("BRIDGE_CALLER", CALLER_RETRY));
    let io_wait = vendetta_protocol::deadline("BRIDGE_IO", IO_WAIT).max(Duration::from_millis(1));
    serve(
        socket,
        BufReader::new(std::io::stdin()),
        Box::new(std::io::stdout()),
        caller::ask_worker,
        BridgeTimeouts {
            first_wait,
            gone_after,
            initial_caller_delay,
            caller_retry: base,
            caller_retry_max: max,
            io_wait,
        },
    )
}

struct BridgeTimeouts {
    first_wait: Duration,
    gone_after: Duration,
    initial_caller_delay: Duration,
    caller_retry: Duration,
    caller_retry_max: Duration,
    io_wait: Duration,
}

/// [`run`] on `input` and `out`, the caller token from `ask`.
fn serve(
    socket: &Path,
    mut input: impl BufRead,
    out: Box<dyn Write + Send>,
    ask: impl FnMut() -> Result<String> + Send + 'static,
    timeouts: BridgeTimeouts,
) -> Result<()> {
    let BridgeTimeouts {
        first_wait,
        gone_after,
        initial_caller_delay,
        caller_retry,
        caller_retry_max,
        io_wait,
    } = timeouts;
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        out: Mutex::new(out),
    });
    let connector_handle = {
        let (shared, socket) = (shared.clone(), socket.to_path_buf());
        thread::Builder::new()
            .name("mcp-bridge".into())
            .spawn(move || connector(shared, socket, gone_after, io_wait))?
    };
    {
        let shared = shared.clone();
        thread::Builder::new()
            .name("mcp-bridge caller".into())
            .spawn(move || {
                run_caller(
                    &shared,
                    ask,
                    initial_caller_delay,
                    caller_retry,
                    caller_retry_max,
                )
            })?;
    }
    let mut line = Vec::new();
    let mut first_request = true;
    while read_line(&mut input, &mut line)? {
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let method = message["method"].as_str().unwrap_or("").to_owned();
        let is_notification = message["id"].is_null();
        let id_key = (!is_notification).then(|| key(&message["id"]));
        let server = {
            let mut state = shared.state.lock().unwrap();
            if method == "initialize" {
                state.initialize = Some(message.clone());
            } else if method == "notifications/initialized" {
                state.initialized = Some(message.clone());
            }
            // One bounded wait per bridge process: only the first request waits
            // (capped at `first_wait`) for the initial `secret_caller` answer
            // and gateway connect. Never wait on notifications, retries, a
            // late-confirmed token while connecting, or reconnects.
            let may_wait = !is_notification && std::mem::take(&mut first_request);
            if may_wait
                && !first_wait.is_zero()
                && state.server.is_none()
                && !state.gone
                && !state.no_token()
            {
                let deadline = Instant::now() + first_wait;
                while state.server.is_none()
                    && !state.gone
                    && !state.no_token()
                    && Instant::now() < deadline
                {
                    let left = deadline.saturating_duration_since(Instant::now());
                    state = shared
                        .changed
                        .wait_timeout(state, left.min(RETRY))
                        .unwrap()
                        .0;
                }
            }
            if let Some(server) = state.server.clone() {
                if method == "notifications/initialized"
                    && server.sent_initialized.swap(true, Ordering::AcqRel)
                {
                    // Already sent on this gateway connection during replay.
                    continue;
                }
                if let Some(ref k) = id_key {
                    state.in_flight.insert(k.clone(), message.clone());
                }
                Some(server)
            } else {
                answer_alone_locked(&shared, &mut state, &message);
                None
            }
        };
        if let Some(server) = server {
            let mut out = line.clone();
            if !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            if server.write_bounded(&out, io_wait).is_err() {
                server.shutdown();
                let mut state = shared.state.lock().unwrap();
                if state
                    .server
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &server))
                {
                    state.server = None;
                }
                if !server.heard.load(Ordering::Acquire)
                    && state.caller.as_deref() == Some(server.token.as_str())
                {
                    state.caller = None;
                    state.caller_asked = true;
                }
                if let Some(k) = id_key
                    && state.in_flight.remove(&k).is_some()
                {
                    answer_alone_locked(&shared, &mut state, &message);
                }
                drop(state);
                shared.changed.notify_all();
            }
        }
    }
    // Claude closed its end: answers still on their way go out first, briefly.
    let deadline = Instant::now() + Duration::from_secs(5);
    let (server, connecting) = {
        let mut state = shared.state.lock().unwrap();
        while !state.in_flight.is_empty() {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            state = shared.changed.wait_timeout(state, left).unwrap().0;
        }
        state.closed = true;
        (state.server.take(), state.connecting.take())
    };
    shared.changed.notify_all();
    if let Some(server) = server {
        server.shutdown();
    }
    if let Some(connecting) = connecting {
        let _ = connecting.shutdown(Shutdown::Both);
    }
    let _ = connector_handle.join();
    Ok(())
}
