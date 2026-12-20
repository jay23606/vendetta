//! One MCP client session to an upstream server: the server runs as the
//! admin through `share::bridge` on one end of a socket pair, and this end
//! speaks MCP to it. The gateway keeps one per upstream to list its tools,
//! and one per upstream a target's session calls.
use super::{
    http::{self, CALLER_FIELD, MAX_LINE, Outcome},
    oauth::Tokens,
    vault::Vault,
};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

/// An MCP server of the library as the gateway reaches it. A header's value
/// is the reference that names it, never the secret.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// The owner signed in to it (`mcp login`).
    pub oauth: bool,
    /// The owner marked it to receive the caller's token (`--caller`).
    pub caller: bool,
    /// What tells a changed definition.
    pub hash: String,
}

impl Server {
    pub fn of(entry: &vendetta_library::entries::McpEntry) -> Self {
        let headers: Vec<(String, String)> = entry
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let mut digest = Sha256::new();
        digest.update(format!(
            "{}\0{}\0{:?}\0{}\0{}",
            entry.name, entry.url, headers, entry.oauth, entry.caller
        ));
        let hash = digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Self {
            name: entry.name.clone(),
            url: entry.url.clone(),
            headers,
            oauth: entry.oauth,
            caller: entry.caller,
            hash,
        }
    }
}

/// How long a server has to answer `initialize`.
pub const INITIALIZE: Duration = Duration::from_secs(30);
/// How long a listing may take.
pub const LIST: Duration = Duration::from_secs(30);
/// The most tools one upstream lists.
pub const MAX_TOOLS: usize = 2000;
/// The protocol version the gateway asks for and answers with.
pub const PROTOCOL: &str = "2025-06-18";

type Reply = std::result::Result<Value, Value>;

/// What an upstream tells its client besides answers: a notification's method.
pub type Notify = Arc<dyn Fn(&str) + Send + Sync>;
/// How a start went, for the picker.
pub type Started = Arc<dyn Fn(Outcome) + Send + Sync>;

pub struct Upstream {
    pub name: String,
    /// The definition's hash it was started with.
    pub hash: String,
    writer: Mutex<UnixStream>,
    pending: Mutex<HashMap<u64, mpsc::SyncSender<Reply>>>,
    next: AtomicU64,
    closed: AtomicBool,
    /// It would not start: the bridge said so.
    failed: AtomicBool,
    /// Its calls carry their caller (`bridge::takes_caller`).
    takes_caller: bool,
}

impl Upstream {
    /// Starts the session to `server` and says `initialize` to it.
    pub fn connect(
        server: &Server,
        vault: &Arc<dyn Vault>,
        tokens: &Arc<Tokens>,
        started: Started,
        notify: Notify,
    ) -> Result<Arc<Self>> {
        let (near, far) = UnixStream::pair()?;
        {
            let (server, vault, tokens) = (server.clone(), vault.clone(), tokens.clone());
            thread::Builder::new()
                .name("gateway upstream".into())
                .spawn(move || {
                    let report = |outcome: Outcome| started(outcome);
                    if let Err(error) = http::serve(far, &server, vault.as_ref(), &tokens, &report)
                    {
                        crate::listen::quiet_error(&format!("gateway {}", server.name), &error);
                    }
                })?;
        }
        Self::start(
            near,
            &server.name,
            &server.hash,
            notify,
            INITIALIZE,
            http::takes_caller(server),
        )
    }

    fn start(
        stream: UnixStream,
        name: &str,
        hash: &str,
        notify: Notify,
        within: Duration,
        takes_caller: bool,
    ) -> Result<Arc<Self>> {
        let upstream = Arc::new(Self {
            name: name.to_owned(),
            hash: hash.to_owned(),
            writer: Mutex::new(stream.try_clone()?),
            pending: Mutex::default(),
            next: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            takes_caller,
        });
        {
            let upstream = upstream.clone();
            thread::Builder::new()
                .name("gateway reader".into())
                .spawn(move || upstream.read(stream, &notify))?;
        }
        let answer = upstream.request(
            "initialize",
            json!({"protocolVersion": PROTOCOL, "capabilities": {},
                   "clientInfo": {"name": "vendetta", "version": env!("CARGO_PKG_VERSION")}}),
            within,
        );
        match answer {
            Ok(_) => {
                upstream.notification("notifications/initialized", json!({}))?;
                Ok(upstream)
            }
            Err(error) => {
                upstream.close();
                Err(error)
            }
        }
    }

    fn read(&self, stream: UnixStream, notify: &Notify) {
        let mut reader = BufReader::new(stream);
        let mut line = Vec::new();
        loop {
            line.clear();
            match (&mut reader)
                .take(MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) | Err(_) => break,
                Ok(_) if line.len() > MAX_LINE => break,
                Ok(_) => {}
            }
            let Ok(message) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let method = message["method"].as_str();
            match (method, message.get("id")) {
                (None, Some(id)) => {
                    let Some(id) = id.as_u64() else { continue };
                    if let Some(waiter) = self.pending.lock().unwrap().remove(&id) {
                        let reply = match message.get("error") {
                            Some(error) => Err(error.clone()),
                            None => Ok(message["result"].clone()),
                        };
                        let _ = waiter.try_send(reply);
                    }
                }
                // The server asks something of its client: roots are none,
                // and nothing else is offered.
                (Some(method), Some(id)) => {
                    let answer = match method {
                        "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
                        "roots/list" => {
                            json!({"jsonrpc": "2.0", "id": id, "result": {"roots": []}})
                        }
                        _ => json!({"jsonrpc": "2.0", "id": id,
                            "error": {"code": -32601, "message": "Not offered through Vendetta"}}),
                    };
                    let _ = self.write(&answer);
                }
                (Some(method), None) => {
                    if method == vendetta_protocol::MCP_START_FAILED {
                        self.failed.store(true, Ordering::Release);
                        break;
                    }
                    notify(method);
                }
                (None, None) => {}
            }
        }
        self.close();
    }

    fn write(&self, message: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        let mut writer = self.writer.lock().unwrap();
        writer.write_all(&line).context("The upstream ended")
    }

    pub fn notification(&self, method: &str, params: Value) -> Result<()> {
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// One request, answered within `timeout`: an error answer is `Err`.
    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        self.ask(method, params, timeout)?.map_err(|error| {
            anyhow!(
                "{}",
                error["message"].as_str().unwrap_or("The server refused")
            )
        })
    }

    /// One request; the server's own error answer is `Ok(Err)`, to pass on.
    pub fn ask(&self, method: &str, params: Value, timeout: Duration) -> Result<Reply> {
        self.ask_for(method, params, timeout, None)
    }

    /// [`Self::ask`] for the agent `caller` names (a verified caller token),
    /// when this server takes it.
    pub fn ask_for(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        caller: Option<&str>,
    ) -> Result<Reply> {
        if self.closed() {
            bail!("{} ended", self.name);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::sync_channel(1);
        self.pending.lock().unwrap().insert(id, sender);
        let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Some(caller) = caller.filter(|_| self.takes_caller) {
            request[CALLER_FIELD] = json!(caller);
        }
        let sent = self.write(&request);
        if let Err(error) = sent {
            self.pending.lock().unwrap().remove(&id);
            return Err(error);
        }
        match receiver.recv_timeout(timeout) {
            Ok(reply) => Ok(reply),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending.lock().unwrap().remove(&id);
                bail!("{} did not answer in time", self.name)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if self.failed.load(Ordering::Acquire) {
                    bail!("{} couldn't start", self.name)
                }
                bail!("{} ended", self.name)
            }
        }
    }

    /// Every tool it lists, page by page.
    pub fn tools(&self) -> Result<Vec<Value>> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(cursor) => json!({"cursor": cursor}),
                None => json!({}),
            };
            let page = self.request("tools/list", params, LIST)?;
            for tool in page["tools"].as_array().into_iter().flatten() {
                if tool["name"].as_str().is_some_and(|name| !name.is_empty()) {
                    tools.push(tool.clone());
                }
            }
            match page["nextCursor"].as_str() {
                Some(next) if tools.len() < MAX_TOOLS && Some(next) != cursor.as_deref() => {
                    cursor = Some(next.to_owned());
                }
                _ => break,
            }
        }
        tools.truncate(MAX_TOOLS);
        Ok(tools)
    }

    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// Ends the session: the server's process group goes with it.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(writer) = self.writer.lock() {
            let _ = writer.shutdown(std::net::Shutdown::Both);
        }
        // Dropping the senders tells every waiter it ended.
        self.pending.lock().unwrap().clear();
    }
}

impl Drop for Upstream {
    fn drop(&mut self) {
        self.close();
    }
}
