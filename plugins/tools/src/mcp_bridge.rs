//! `vendetta mcp-bridge SOCKET` (its code here, run by the `vendetta` binary
//! every sandbox carries): the MCP server Claude starts for a server
//! the admin shares. It relays JSON-RPC lines between Claude (stdio) and the
//! admin's proxy (`SOCKET`), which runs the server as the admin.
//!
//! The admin's change to the server ends its connection: the bridge connects
//! again, replays Claude's `initialize`, and tells Claude its tools changed
//! (`notifications/tools/list_changed`), so the session lists them again
//! without a restart. Calls in flight then get an error and are never sent
//! again. While the server is gone (no longer shared), lists are empty and
//! calls are refused, until it comes back.
//!
//! It names the agent it runs under to the gateway on each connection with
//! that agent's caller token (`secret_caller` from its own worker; in a
//! sandbox the host signs it), which the gateway has the worker check before
//! a call carries it (`gateway::session::CALLER`). While the worker has not
//! confirmed an agent yet, the bridge answers lists empty and refuses calls at
//! once, keeps asking in the background with a bounded backoff, and once the
//! token arrives connects, replays `initialize`, and sends
//! `notifications/tools/list_changed`.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};

const MAX_LINE: usize = 4 * 1024 * 1024;
/// How long the bridge waits for the server before answering for it, and its
/// socket may be missing before it is gone (`VENDETTA_TEST_BRIDGE_GONE_MS` in a test).
const FIRST: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(250);
const REPLAY: &str = "vendetta-bridge-initialize";
/// How long the worker has to give the caller token: in a sandbox, its host signs it.
const CALLER_WAIT: Duration = Duration::from_secs(30);
/// Wait before asking the worker again for a caller token (`VENDETTA_TEST_BRIDGE_CALLER_MS`),
/// doubling up to [`CALLER_RETRY_MAX`].
const CALLER_RETRY: Duration = Duration::from_secs(1);
const CALLER_RETRY_MAX: Duration = Duration::from_secs(30);

#[derive(Default)]
struct State {
    /// The live connection's writer.
    server: Option<UnixStream>,
    /// Claude's `initialize` and `initialized`, replayed on each new connection.
    initialize: Option<Value>,
    initialized: Option<Value>,
    /// Requests sent to the server and not yet answered: each by id, with
    /// the request.
    in_flight: BTreeMap<String, Value>,
    /// What the server said it can do, from its first `initialize` answer.
    capabilities: Value,
    /// The bridge answered `initialize` itself: the server was not there.
    answered_initialize: bool,
    /// Ever connected, and gone now.
    gone: bool,
    /// The calling agent's caller token, once its worker gave it.
    caller: Option<String>,
    /// At least one `secret_caller` attempt returned: while `caller` is `None`,
    /// requests answer at once while background retries continue.
    caller_asked: bool,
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

/// The line that names the agent to the gateway.
fn caller_line(token: &str) -> Vec<u8> {
    let mut line = json!({"jsonrpc": "2.0", "method": crate::gateway::session::CALLER,
        "params": {"token": token}})
    .to_string()
    .into_bytes();
    line.push(b'\n');
    line
}

/// This process's agent's caller token, from its worker.
fn ask_worker() -> Result<String> {
    ask_at(&vendetta_protocol::socket_path()?)
}

/// Asks the worker at `socket` for this process's agent's caller token.
fn ask_at(socket: &Path) -> Result<String> {
    let client = vendetta_protocol::Client::connect(socket, "mcp-bridge")?;
    let answer = client.call_timeout(
        vendetta_protocol::secrets::SECRET_CALLER,
        json!({}),
        CALLER_WAIT,
    )?;
    let token = answer["token"].as_str().unwrap_or_default();
    anyhow::ensure!(token.starts_with("vc1."), "No caller token");
    Ok(token.to_owned())
}

fn next_caller_wait(wait: Duration, base: Duration, max: Duration) -> Duration {
    if wait.is_zero() {
        base
    } else {
        wait.saturating_mul(2).min(max)
    }
}

/// Sleeps for `duration`, returning `true` if stdin closed meanwhile.
fn wait_or_closed(shared: &Shared, duration: Duration) -> bool {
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

/// Keeps asking `ask` with bounded backoff until it returns a token (or stdin
/// closes), and wakes `connector` and any waiter when the state changes.
fn name_caller(
    shared: &Shared,
    mut ask: impl FnMut() -> Result<String>,
    base: Duration,
    max: Duration,
) {
    let mut wait = Duration::ZERO;
    loop {
        if wait_or_closed(shared, wait) {
            return;
        }
        match ask() {
            Ok(token) => {
                let mut state = shared.state.lock().unwrap();
                state.caller = Some(token);
                state.caller_asked = true;
                drop(state);
                shared.changed.notify_all();
                return;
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
            state.answered_initialize = true;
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

/// Replays `initialize` on a new gateway connection and reads lines until its
/// reply (`REPLAY`), returning the server's capabilities on success.
fn replay_initialize(
    writer: &mut UnixStream,
    reader: &mut BufReader<UnixStream>,
    mut initialize: Value,
) -> Option<Value> {
    initialize["id"] = json!(REPLAY);
    let mut line = initialize.to_string();
    line.push('\n');
    writer.write_all(line.as_bytes()).ok()?;
    let mut answer = Vec::new();
    while let Ok(true) = read_line(reader, &mut answer) {
        let value = serde_json::from_slice::<Value>(&answer).unwrap_or_default();
        if value["id"] == REPLAY {
            return Some(value["result"]["capabilities"].clone());
        }
    }
    None
}

/// Keeps a connection to the server: on each, replays the handshake, then
/// relays what the server says until it ends.
fn connector(shared: Arc<Shared>, socket: PathBuf) {
    let mut ever = false;
    let gone_after = crate::timer("BRIDGE_GONE", FIRST);
    // The wait before connecting again after a connection the server said
    // nothing on: one refused on the way (a link of another version, a
    // proxy down) ends at once, and is never retried in a spin.
    let mut quiet = Duration::ZERO;
    // The gateway takes a connection only from an agent its worker
    // confirms: the caller token is the first line, before any MCP. Wait
    // until a retry obtains one (or stdin closes).
    let token = {
        let mut state = shared.state.lock().unwrap();
        while state.caller.is_none() && !state.closed {
            state = shared.changed.wait(state).unwrap();
        }
        if state.closed {
            return;
        }
        state.caller.clone()
    };
    let Some(token) = token else {
        return;
    };
    // Since when the server has not been there: once we have a token, or
    // after a connection ended (a changed definition restarts it at once).
    let mut missing_since = Instant::now();
    loop {
        if wait_or_closed(&shared, quiet) {
            return;
        }
        let stream = match UnixStream::connect(&socket) {
            Ok(stream) => stream,
            Err(_) => {
                // Not there for a while: gone, and requests are answered here.
                if missing_since.elapsed() >= gone_after {
                    let mut state = shared.state.lock().unwrap();
                    if !state.gone {
                        state.gone = true;
                        let capabilities = state.capabilities.clone();
                        drop(state);
                        shared.changed.notify_all();
                        if ever {
                            shared.list_changed(&capabilities);
                        }
                    }
                }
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
        let Ok(mut writer) = stream.try_clone() else {
            if wait_or_closed(&shared, RETRY) {
                return;
            }
            continue;
        };
        if writer.write_all(&caller_line(&token)).is_err() {
            quiet = unheard(quiet);
            continue;
        }
        let (mut again, initialize) = {
            let state = shared.state.lock().unwrap();
            (ever || state.answered_initialize, state.initialize.clone())
        };
        let mut reader = BufReader::new(stream);
        let mut heard = false;
        let mut replayed_capabilities: Option<Value> = None;
        // A later connection replays Claude's handshake, its answer kept here.
        if again && let Some(initialize) = initialize {
            match replay_initialize(&mut writer, &mut reader, initialize) {
                Some(capabilities) => {
                    replayed_capabilities = Some(capabilities);
                    (heard, quiet) = (true, Duration::ZERO);
                }
                None => {
                    quiet = unheard(quiet);
                    continue;
                }
            }
        }
        let capabilities = loop {
            let mut state = shared.state.lock().unwrap();
            if state.closed {
                return;
            }
            if !again && state.answered_initialize {
                // `serve()` answered `initialize` alone while we connected:
                // replay it now before publishing `state.server`.
                again = true;
                let init = state.initialize.clone();
                drop(state);
                if let Some(init) = init {
                    match replay_initialize(&mut writer, &mut reader, init) {
                        Some(capabilities) => {
                            replayed_capabilities = Some(capabilities);
                            (heard, quiet) = (true, Duration::ZERO);
                        }
                        None => {
                            quiet = unheard(quiet);
                            break None;
                        }
                    }
                }
                continue;
            }
            if let Some(capabilities) = replayed_capabilities.take() {
                state.capabilities = capabilities;
            }
            if again && let Some(initialized) = &state.initialized {
                let mut line = initialized.to_string();
                line.push('\n');
                if writer.write_all(line.as_bytes()).is_err() {
                    drop(state);
                    quiet = unheard(quiet);
                    break None;
                }
            }
            state.server = Some(writer);
            state.gone = false;
            let capabilities = state.capabilities.clone();
            drop(state);
            break Some(capabilities);
        };
        let Some(capabilities) = capabilities else {
            continue;
        };
        shared.changed.notify_all();
        if again {
            shared.list_changed(&capabilities);
        }
        ever = true;
        let mut line = Vec::new();
        while let Ok(true) = read_line(&mut reader, &mut line) {
            heard = true;
            quiet = Duration::ZERO;
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if !message["id"].is_null() && message.get("method").is_none() {
                let mut state = shared.state.lock().unwrap();
                state.in_flight.remove(&key(&message["id"]));
                if state.capabilities.is_null()
                    && let Some(capabilities) = message["result"].get("capabilities")
                {
                    state.capabilities = capabilities.clone();
                }
            }
            shared.emit(&message);
        }
        if !heard {
            quiet = unheard(quiet);
        }
        if shared.state.lock().unwrap().closed {
            return;
        }
        // The server's connection ended: what was in flight fails, once.
        missing_since = Instant::now();
        let lost = {
            let mut state = shared.state.lock().unwrap();
            state.server = None;
            std::mem::take(&mut state.in_flight)
        };
        for request in lost.into_values() {
            shared.error(
                &request["id"],
                "The server changed while this ran; it was not sent again",
            );
        }
    }
}

/// The next wait after a connection that ended unheard: [`RETRY`], doubling
/// to eight times it.
fn unheard(quiet: Duration) -> Duration {
    (quiet * 2).clamp(RETRY, RETRY * 8)
}

/// Relays Claude's stdio to the shared server at `socket`.
pub fn run(socket: &Path) -> Result<()> {
    let first = crate::timer("BRIDGE_GONE", FIRST);
    let base = crate::timer("BRIDGE_CALLER", CALLER_RETRY).max(Duration::from_millis(1));
    let max = base.saturating_mul(30).min(CALLER_RETRY_MAX).max(base);
    serve(
        socket,
        BufReader::new(std::io::stdin()),
        Box::new(std::io::stdout()),
        ask_worker,
        first,
        base,
        max,
    )
}

/// [`run`] on `input` and `out`, the caller token from `ask`.
fn serve(
    socket: &Path,
    mut input: impl BufRead,
    out: Box<dyn Write + Send>,
    ask: impl FnMut() -> Result<String> + Send + 'static,
    first: Duration,
    caller_retry: Duration,
    caller_retry_max: Duration,
) -> Result<()> {
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        out: Mutex::new(out),
    });
    {
        let (shared, socket) = (shared.clone(), socket.to_path_buf());
        thread::Builder::new()
            .name("mcp-bridge".into())
            .spawn(move || connector(shared, socket))?;
    }
    {
        let shared = shared.clone();
        thread::Builder::new()
            .name("mcp-bridge caller".into())
            .spawn(move || name_caller(&shared, ask, caller_retry, caller_retry_max))?;
    }
    let mut line = Vec::new();
    let mut wait_deadline: Option<Instant> = None;
    while read_line(&mut input, &mut line)? {
        let Ok(message) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let method = message["method"].as_str().unwrap_or("").to_owned();
        let mut state = shared.state.lock().unwrap();
        if method == "initialize" {
            state.initialize = Some(message.clone());
        } else if method == "notifications/initialized" {
            state.initialized = Some(message.clone());
        }
        // Wait briefly for the server while a first token ask or reconnect may
        // still succeed; never once a token attempt failed, once the server is
        // gone, or once the wait budget expired.
        if state.server.is_none() && !state.gone && !state.no_token() {
            let deadline = *wait_deadline.get_or_insert_with(|| Instant::now() + first);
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
        if state.server.is_some() {
            wait_deadline = None;
            if !message["id"].is_null() {
                state.in_flight.insert(key(&message["id"]), message.clone());
            }
            let mut out = line.clone();
            if !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            let sent = state
                .server
                .as_mut()
                .is_some_and(|server| server.write_all(&out).is_ok());
            if !sent {
                state.in_flight.remove(&key(&message["id"]));
                answer_alone_locked(&shared, &mut state, &message);
            }
        } else {
            answer_alone_locked(&shared, &mut state, &message);
        }
    }
    // Claude closed its end: answers still on their way go out first, briefly.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !shared.state.lock().unwrap().in_flight.is_empty() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let server = {
        let mut state = shared.state.lock().unwrap();
        state.closed = true;
        state.server.take()
    };
    shared.changed.notify_all();
    if let Some(server) = server {
        let _ = server.shutdown(std::net::Shutdown::Both);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_while_gone_get_empty_lists_and_refusals() {
        // Answers go to stdout; this checks what is answered, by shape.
        let shared = Shared {
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            out: Mutex::new(Box::new(std::io::stdout())),
        };
        let mut state = shared.state.lock().unwrap();
        answer_alone_locked(
            &shared,
            &mut state,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        );
        assert!(state.answered_initialize);
    }

    #[test]
    fn a_server_that_ends_every_connection_at_once_is_never_spun_on() {
        // As a link of another version refuses each connection: accepted,
        // then ended before a word.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("server.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let accepted = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        {
            let accepted = accepted.clone();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    drop(stream);
                    accepted.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                }
            });
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                caller: Some("vc1.test".into()),
                caller_asked: true,
                ..State::default()
            }),
            changed: Condvar::new(),
            out: Mutex::new(Box::new(std::io::stdout())),
        });
        let started = Instant::now();
        {
            let shared = shared.clone();
            thread::spawn(move || connector(shared, path));
        }
        // It tries again, after 250 ms, then 500: a spin makes thousands meanwhile.
        let count = || accepted.load(std::sync::atomic::Ordering::Acquire);
        while count() < 3 {
            assert!(started.elapsed() < Duration::from_secs(20), "it gave up");
            thread::sleep(Duration::from_millis(5));
        }
        let elapsed = started.elapsed();
        shared.state.lock().unwrap().closed = true;
        shared.changed.notify_all();
        assert!(
            elapsed >= RETRY * 3 && count() <= 4,
            "{} connections in {elapsed:?}",
            count()
        );
    }

    /// Lines a test reads back from what the bridge wrote.
    #[derive(Clone, Default)]
    struct Written(Arc<(Mutex<Vec<u8>>, Condvar)>);

    impl Written {
        fn lines(&self) -> Vec<Value> {
            let text = String::from_utf8(self.0.0.lock().unwrap().clone()).unwrap();
            text.lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }

        fn wait_for(&self, count: usize) -> Vec<Value> {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut guard = self.0.0.lock().unwrap();
            loop {
                let text = String::from_utf8_lossy(&guard);
                if text.lines().count() >= count {
                    return text
                        .lines()
                        .map(|line| serde_json::from_str(line).unwrap())
                        .collect();
                }
                let left = deadline
                    .checked_duration_since(Instant::now())
                    .expect("timed out waiting for bridge output");
                guard = self.0.1.wait_timeout(guard, left).unwrap().0;
            }
        }
    }

    impl Write for Written {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.0.lock().unwrap().extend_from_slice(bytes);
            self.0.1.notify_all();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn send_json(writer: &mut impl Write, message: &Value) {
        let mut line = message.to_string();
        line.push('\n');
        writer.write_all(line.as_bytes()).unwrap();
        writer.flush().unwrap();
    }

    struct GatewayRecord {
        tokens: Vec<String>,
        handshakes: Vec<(bool, bool)>,
    }

    /// Mock gateway accepting connections whose first line is a confirmed caller
    /// token, recording each connection's token and handshake replay.
    fn spawn_mock_gateway(path: &Path, tool_name: &'static str) -> Arc<Mutex<GatewayRecord>> {
        let listener = std::os::unix::net::UnixListener::bind(path).unwrap();
        let record = Arc::new(Mutex::new(GatewayRecord {
            tokens: Vec::new(),
            handshakes: Vec::new(),
        }));
        let shared_record = record.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let record = shared_record.clone();
                thread::spawn(move || {
                    let mut writer = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut line = Vec::new();
                    let Ok(true) = read_line(&mut reader, &mut line) else {
                        return;
                    };
                    let caller: Value = serde_json::from_slice(&line).unwrap();
                    assert_eq!(caller["method"], crate::gateway::session::CALLER);
                    let token = caller["params"]["token"].as_str().unwrap().to_owned();
                    assert!(token.starts_with("vc1."), "{caller}");
                    let idx = {
                        let mut guard = record.lock().unwrap();
                        guard.tokens.push(token);
                        guard.handshakes.push((false, false));
                        guard.handshakes.len() - 1
                    };

                    while let Ok(true) = read_line(&mut reader, &mut line) {
                        let msg: Value = serde_json::from_slice(&line).unwrap();
                        let method = msg["method"].as_str().unwrap_or("");
                        if method == "notifications/initialized" {
                            record.lock().unwrap().handshakes[idx].1 = true;
                            continue;
                        }
                        let Some(id) = msg.get("id").filter(|id| !id.is_null()) else {
                            continue;
                        };
                        let result = match method {
                            "initialize" => {
                                record.lock().unwrap().handshakes[idx].0 = true;
                                json!({
                                    "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                                    "capabilities": {"tools": {"listChanged": true}},
                                    "serverInfo": {"name": "vendetta", "version": "1"},
                                })
                            }
                            "tools/list" => json!({
                                "tools": [{"name": tool_name, "description": "test", "inputSchema": {"type": "object"}}]
                            }),
                            "tools/call" => json!({
                                "content": [{"type": "text", "text": format!("called:{tool_name}")}]
                            }),
                            _ => json!({}),
                        };
                        send_json(
                            &mut writer,
                            &json!({"jsonrpc": "2.0", "id": id, "result": result}),
                        );
                    }
                });
            }
        });
        record
    }

    #[test]
    fn caller_retry_backoff_doubles_and_caps() {
        let base = Duration::from_secs(1);
        let max = Duration::from_secs(30);
        let mut wait = Duration::ZERO;
        let mut steps = Vec::new();
        for _ in 0..7 {
            wait = next_caller_wait(wait, base, max);
            steps.push(wait);
        }
        assert_eq!(
            steps,
            vec![
                Duration::from_secs(1),
                Duration::from_secs(2),
                Duration::from_secs(4),
                Duration::from_secs(8),
                Duration::from_secs(16),
                Duration::from_secs(30),
                Duration::from_secs(30),
            ]
        );
    }

    /// Before the worker confirms an agent, lists are empty and calls are refused
    /// at once without waiting on retries or reaching the gateway.
    #[test]
    fn a_bridge_no_agent_runs_answers_at_once_and_refuses_calls() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gateway.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let probe = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "navigate", "arguments": {}}}),
        ]
        .iter()
        .map(|message| format!("{message}\n"))
        .collect::<String>();
        let written = Written::default();
        let started = Instant::now();
        serve(
            &path,
            std::io::Cursor::new(probe.into_bytes()),
            Box::new(written.clone()),
            || anyhow::bail!("secrets_denied: inside a sandbox, only its agents ask for secrets"),
            FIRST,
            Duration::from_secs(1),
            Duration::from_secs(30),
        )
        .unwrap();
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
        let answers = written.lines();
        assert_eq!(answers.len(), 3, "{answers:?}");
        assert_eq!(
            answers[0]["result"]["serverInfo"]["name"],
            "vendetta-bridge"
        );
        assert_eq!(answers[1]["result"]["tools"], json!([]));
        assert_eq!(answers[2]["error"]["message"], UNCONFIRMED);
        // Nothing reached the gateway's socket.
        assert!(listener.accept().is_err());
    }

    /// First `secret_caller` fails, second succeeds: `tools/list` is empty at first,
    /// calls refuse immediately naming the unconfirmed state, then `list_changed`
    /// arrives and the next `tools/list` returns the gateway's tools.
    #[test]
    fn first_token_failure_lists_empty_then_notifies_and_lists_tools_once_confirmed() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = dir.path().join("gateway.sock");
        let record = spawn_mock_gateway(&gateway, "navigate");

        let (stdin_read, mut stdin_write) = UnixStream::pair().unwrap();
        let written = Written::default();
        let allow_token = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let bridge = {
            let gateway = gateway.clone();
            let written = written.clone();
            let allow_token = allow_token.clone();
            let attempts = attempts.clone();
            thread::spawn(move || {
                serve(
                    &gateway,
                    BufReader::new(stdin_read),
                    Box::new(written),
                    move || {
                        attempts.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        if allow_token.load(std::sync::atomic::Ordering::Acquire) {
                            Ok("vc1.confirmed".into())
                        } else {
                            anyhow::bail!("secrets_denied: not one of the sandbox's running agents")
                        }
                    },
                    FIRST,
                    Duration::from_millis(20),
                    Duration::from_millis(160),
                )
            })
        };

        let started = Instant::now();
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "navigate", "arguments": {}}}),
        );

        let before = written.wait_for(3);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(before[0]["result"]["serverInfo"]["name"], "vendetta-bridge");
        assert_eq!(before[1]["result"]["tools"], json!([]));
        assert_eq!(before[2]["error"]["message"], UNCONFIRMED);
        // Rule 36: nothing connected to the gateway before a confirmed token arrived.
        assert!(record.lock().unwrap().tokens.is_empty());

        // Worker now confirms the agent; retry picks up the token and notifies Claude.
        allow_token.store(true, std::sync::atomic::Ordering::Release);
        let after_notify = written.wait_for(4);
        assert_eq!(
            after_notify[3]["method"],
            "notifications/tools/list_changed"
        );

        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": {"name": "navigate", "arguments": {}}}),
        );
        let final_lines = written.wait_for(6);
        assert_eq!(final_lines[4]["result"]["tools"][0]["name"], "navigate");
        assert_eq!(
            final_lines[5]["result"]["content"][0]["text"],
            "called:navigate"
        );
        {
            let guard = record.lock().unwrap();
            assert_eq!(guard.tokens.as_slice(), ["vc1.confirmed"]);
            assert_eq!(guard.handshakes.as_slice(), [(true, true)]);
        }
        assert!(attempts.load(std::sync::atomic::Ordering::Acquire) >= 2);

        drop(stdin_write);
        bridge.join().unwrap().unwrap();
    }

    /// A stalled first `secret_caller` only spends the initial wait budget once;
    /// `initialize`, `tools/list`, and `tools/call` all answer at once, and the
    /// bridge still connects and notifies when the token finally arrives.
    #[test]
    fn slow_first_token_request_answers_without_waiting_per_request() {
        let dir = tempfile::tempdir().unwrap();
        let gateway = dir.path().join("gateway.sock");
        let record = spawn_mock_gateway(&gateway, "delayed_tool");

        let (stdin_read, mut stdin_write) = UnixStream::pair().unwrap();
        let written = Written::default();
        let release = Arc::new((Mutex::new(false), Condvar::new()));

        let bridge = {
            let gateway = gateway.clone();
            let written = written.clone();
            let release = release.clone();
            thread::spawn(move || {
                serve(
                    &gateway,
                    BufReader::new(stdin_read),
                    Box::new(written),
                    move || {
                        let mut ready = release.0.lock().unwrap();
                        while !*ready {
                            ready = release.1.wait(ready).unwrap();
                        }
                        Ok("vc1.delayed".into())
                    },
                    Duration::from_millis(80),
                    Duration::from_millis(20),
                    Duration::from_millis(160),
                )
            })
        };

        let started = Instant::now();
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": "probe-1", "method": "server/discover", "params": {}}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        );
        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "delayed_tool", "arguments": {}}}),
        );

        let before = written.wait_for(4);
        // Only one 80 ms budget was spent across all four requests, not 4 * 80 ms or 30 s.
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(before[0]["error"]["message"], UNCONFIRMED);
        assert_eq!(before[1]["result"]["serverInfo"]["name"], "vendetta-bridge");
        assert_eq!(before[2]["result"]["tools"], json!([]));
        assert_eq!(before[3]["error"]["message"], UNCONFIRMED);
        assert!(record.lock().unwrap().tokens.is_empty());

        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        let after_notify = written.wait_for(5);
        assert_eq!(
            after_notify[4]["method"],
            "notifications/tools/list_changed"
        );

        send_json(
            &mut stdin_write,
            &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
        );
        let listed = written.wait_for(6);
        assert_eq!(listed[5]["result"]["tools"][0]["name"], "delayed_tool");
        {
            let guard = record.lock().unwrap();
            assert_eq!(guard.tokens.as_slice(), ["vc1.delayed"]);
            assert_eq!(guard.handshakes.as_slice(), [(true, true)]);
        }

        drop(stdin_write);
        bridge.join().unwrap().unwrap();
    }

    /// N bridges started at once against a worker that discovers its agents late:
    /// all answer empty at once, none touch the gateway until confirmed, and all
    /// emit `list_changed` and list tools once the worker confirms them.
    #[test]
    fn start_burst_against_late_discovering_worker_confirms_all_bridges() {
        use vendetta_protocol::{Frame, PROTOCOL, Welcome, read_frame, write_frame};

        const N: usize = 10;
        let dir = tempfile::tempdir().unwrap();
        let worker_sock = dir.path().join("worker.sock");
        let gateway_sock = dir.path().join("gateway.sock");
        let record = spawn_mock_gateway(&gateway_sock, "burst_tool");

        let discovered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let next_id = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        {
            let listener = std::os::unix::net::UnixListener::bind(&worker_sock).unwrap();
            let discovered = discovered.clone();
            let next_id = next_id.clone();
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let discovered = discovered.clone();
                    let next_id = next_id.clone();
                    thread::spawn(move || {
                        let mut writer = stream.try_clone().unwrap();
                        let mut reader = BufReader::new(stream);
                        while let Ok(Some(frame)) = read_frame(&mut reader) {
                            let Frame::Request { id, method, .. } = frame else {
                                continue;
                            };
                            let response = match method.as_str() {
                                "hello" => Frame::Response {
                                    id,
                                    result: Some(
                                        serde_json::to_value(Welcome {
                                            protocol: PROTOCOL,
                                            tmux_socket: PathBuf::new(),
                                            build: Default::default(),
                                        })
                                        .unwrap(),
                                    ),
                                    error: None,
                                },
                                vendetta_protocol::secrets::SECRET_CALLER => {
                                    if discovered.load(std::sync::atomic::Ordering::Acquire) {
                                        let n = next_id
                                            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                                        Frame::Response {
                                            id,
                                            result: Some(
                                                json!({"token": format!("vc1.burst-{n}")}),
                                            ),
                                            error: None,
                                        }
                                    } else {
                                        Frame::Response {
                                            id,
                                            result: None,
                                            error: Some(
                                                "secrets_denied: inside a sandbox, only its agents ask for secrets"
                                                    .into(),
                                            ),
                                        }
                                    }
                                }
                                _ => Frame::Response {
                                    id,
                                    result: None,
                                    error: Some("unexpected".into()),
                                },
                            };
                            if write_frame(&mut writer, &response).is_err() {
                                break;
                            }
                        }
                    });
                }
            });
        }

        let mut bridges = Vec::new();
        for _ in 0..N {
            let (stdin_read, mut stdin_write) = UnixStream::pair().unwrap();
            let written = Written::default();
            let gateway = gateway_sock.clone();
            let worker = worker_sock.clone();
            let out = written.clone();
            let handle = thread::spawn(move || {
                serve(
                    &gateway,
                    BufReader::new(stdin_read),
                    Box::new(out),
                    move || ask_at(&worker),
                    FIRST,
                    Duration::from_millis(20),
                    Duration::from_millis(160),
                )
            });
            send_json(
                &mut stdin_write,
                &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {"protocolVersion": "2025-06-18", "capabilities": {}}}),
            );
            send_json(
                &mut stdin_write,
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            );
            send_json(
                &mut stdin_write,
                &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            );
            send_json(
                &mut stdin_write,
                &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                    "params": {"name": "burst_tool", "arguments": {}}}),
            );
            bridges.push((stdin_write, written, handle));
        }

        for (_, written, _) in &bridges {
            let before = written.wait_for(3);
            assert_eq!(before[0]["result"]["serverInfo"]["name"], "vendetta-bridge");
            assert_eq!(before[1]["result"]["tools"], json!([]));
            assert_eq!(before[2]["error"]["message"], UNCONFIRMED);
        }
        assert!(record.lock().unwrap().tokens.is_empty());

        // Worker discovers all N agents late; all N bridges recover and list tools.
        discovered.store(true, std::sync::atomic::Ordering::Release);
        for (stdin_write, written, _) in &mut bridges {
            let notified = written.wait_for(4);
            assert_eq!(notified[3]["method"], "notifications/tools/list_changed");
            send_json(
                stdin_write,
                &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
            );
            let listed = written.wait_for(5);
            assert_eq!(listed[4]["result"]["tools"][0]["name"], "burst_tool");
        }
        {
            let guard = record.lock().unwrap();
            assert_eq!(guard.tokens.len(), N);
            assert!(guard.handshakes.iter().all(|&h| h == (true, true)));
        }

        for (stdin_write, _, handle) in bridges {
            drop(stdin_write);
            handle.join().unwrap().unwrap();
        }
    }
}
