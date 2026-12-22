//! The background server Codex's terminals share: which conversation each
//! terminal shows. Such a terminal runs no conversation itself, but it hosts
//! an MCP server for those it opens, on a loopback port of its own. The
//! background server says which port each conversation was given, over its
//! control socket, and the kernel which terminal listens there.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    io,
    os::unix::{ffi::OsStringExt, net::UnixStream},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tungstenite::{Message, WebSocket, protocol::WebSocketConfig};
use vendetta_harness::{
    detect, serving,
    wire::{Client, ClientsQuery, Process, Shown},
};
use vendetta_protocol::Detect;
use vendetta_protocol_rt::{
    bounded::{self, Within},
    process,
};

/// The server's control socket, under its `CODEX_HOME`.
const SOCKET: &str = "app-server-control/app-server-control.sock";
/// The MCP server a terminal hosts for its conversations.
const TERMINAL_MCP: &str = "codex_tui";
/// How long all of one [`clients`] answer may take, below the call's deadline.
const ANSWER_BY: Duration = Duration::from_secs(2);
/// How long a hook, which its conversation waits on, may ask.
const HOOK_BY: Duration = Duration::from_secs(1);
/// The most loaded conversations asked about.
const MAX_LOADED: usize = 512;
/// The largest answer read.
const MAX_ANSWER: usize = 8 * 1024 * 1024;

/// A conversation the server has loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Loaded {
    id: String,
    /// The port of the terminal it was opened from.
    port: Option<u16>,
    /// Its rollout, once it has one.
    transcript: Option<PathBuf>,
}

/// What each terminal in `query` that is a client of one of its servers shows.
pub(crate) fn clients(query: &ClientsQuery) -> Result<Vec<Client>> {
    let deadline = Instant::now() + ANSWER_BY;
    let terminals: Vec<(&Process, HashSet<u16>)> = query
        .clients
        .iter()
        .filter(|client| client.alive() && !runs_its_own(client.pid))
        .map(|client| (client, serving::ports(client.pid)))
        // One that hosts nothing is an older Codex before its first prompt.
        .filter(|(_, ports)| !ports.is_empty())
        .collect();
    if terminals.is_empty() {
        return Ok(Vec::new());
    }
    let mut loaded = Vec::new();
    for server in query.servers.iter().filter(|server| server.alive()) {
        if let Some(stream) = connect(server.pid, deadline)? {
            let mut asked = Asked::new(&stream, deadline)?;
            loaded.extend(asked.loaded()?.into_iter().map(|one| (server, one)));
        }
    }
    Ok(terminals
        .into_iter()
        .map(|(client, ports)| Client {
            process: client.clone(),
            shows: shown(&ports, &loaded),
        })
        .collect())
}

/// The one conversation opened from a terminal listening on `ports`. With
/// several, as for a minute after `/new`, or none, as in a terminal that
/// joined a conversation another one opened, which it shows is not known.
fn shown(ports: &HashSet<u16>, loaded: &[(&Process, Loaded)]) -> Option<Shown> {
    let mut opened = loaded
        .iter()
        .filter(|(_, one)| one.port.is_some_and(|port| ports.contains(&port)));
    let (server, one) = opened.next()?;
    opened.next().is_none().then(|| Shown {
        server: (*server).clone(),
        session_id: one.id.clone(),
        transcript: one.transcript.clone(),
    })
}

/// The terminal among `processes` that server `server` runs conversation
/// `session_id` for.
pub(crate) fn conversation_client(
    server: u32,
    session_id: &str,
    processes: &HashMap<u32, (u32, String)>,
    agents: &Detect,
) -> Result<Option<u32>> {
    let deadline = Instant::now() + HOOK_BY;
    let Some(stream) = connect(server, deadline)? else {
        return Ok(None);
    };
    let Read::Root(Loaded {
        port: Some(port), ..
    }) = Asked::new(&stream, deadline)?.read(session_id)?
    else {
        return Ok(None);
    };
    let uid = process::uid();
    Ok(processes
        .iter()
        .filter(|(_, (_, name))| agents.names.contains(name))
        .map(|(pid, (_, name))| (*pid, name))
        .filter(|(pid, name)| {
            let command_line = process::command_line(*pid).unwrap_or_default();
            detect::identifies(agents, name, &command_line)
                && process::owner(*pid) == Some(uid)
                && serving::ports(*pid).contains(&port)
        })
        .map(|(pid, _)| pid)
        .next())
}

/// Whether process `pid` runs a conversation itself: it holds a rollout or
/// a conversation's writer lock open.
fn runs_its_own(pid: u32) -> bool {
    process::open_files(pid).iter().any(|path| {
        let named = |path: Option<&Path>, matches: fn(&str) -> bool| {
            path.and_then(Path::file_name)
                .is_some_and(|name| matches(&name.to_string_lossy()))
        };
        named(Some(path), |name| name.starts_with("rollout-"))
            || named(path.parent(), |folder| folder == "thread-writer-locks")
    })
}

/// A connection to the control socket process `server` listens on; none when
/// it is no shared server, such as an editor's own.
fn connect(server: u32, deadline: Instant) -> Result<Option<UnixStream>> {
    let Some(home) = home(server) else {
        return Ok(None);
    };
    // A link: the folder it names keeps the path short enough for a socket.
    let Ok(socket) = home.join(SOCKET).canonicalize() else {
        return Ok(None);
    };
    let stream = match bounded::connect(&socket, deadline) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error).context("The Codex server took no connection"),
    };
    let (pid, uid) = process::peer(&stream)?;
    Ok((pid == server && uid == process::uid()).then_some(stream))
}

/// Process `pid`'s `CODEX_HOME`, or `~/.codex`.
fn home(pid: u32) -> Option<PathBuf> {
    let environment = process::environment(pid)?;
    let variable = |name: &str| {
        environment
            .split(|byte| *byte == 0)
            .find_map(|entry| entry.strip_prefix(name.as_bytes())?.strip_prefix(b"="))
            .filter(|value| !value.is_empty())
            .map(|value| PathBuf::from(OsString::from_vec(value.to_vec())))
    };
    variable("CODEX_HOME").or_else(|| Some(variable("HOME")?.join(".codex")))
}

/// What the server says of one conversation.
enum Read {
    /// A conversation of a terminal's own.
    Root(Loaded),
    /// A sub-agent's, or one kept nowhere, such as the one that writes a title.
    Other,
    /// It refused, as for one it no longer has loaded.
    Refused,
}

/// One connection's requests to a server, all answered by one deadline.
struct Asked<'a> {
    socket: WebSocket<Within<'a>>,
    last: u64,
}

impl<'a> Asked<'a> {
    fn new(stream: &'a UnixStream, deadline: Instant) -> Result<Self> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_ANSWER))
            .max_frame_size(Some(MAX_ANSWER));
        let (socket, _) = tungstenite::client::client_with_config(
            "ws://localhost/",
            Within::new(stream, deadline),
            Some(config),
        )
        .map_err(|error| anyhow::anyhow!("The Codex server refused the connection: {error}"))?;
        let mut asked = Self { socket, last: 0 };
        asked
            .call(
                "initialize",
                json!({
                    "clientInfo": {"name": "vendetta", "version": env!("CARGO_PKG_VERSION")},
                    "capabilities": {"experimentalApi": false},
                }),
            )?
            .context("The Codex server refused to initialize")?;
        asked.send(&json!({"method": "initialized"}))?;
        Ok(asked)
    }

    fn send(&mut self, message: &Value) -> Result<()> {
        Ok(self.socket.send(Message::text(message.to_string()))?)
    }

    /// The result of `method`, or none when the server answers an error. What
    /// it sends unasked is passed over.
    fn call(&mut self, method: &str, params: Value) -> Result<Option<Value>> {
        self.last += 1;
        self.send(&json!({"id": self.last, "method": method, "params": params}))?;
        loop {
            let text = match self.socket.read()? {
                Message::Text(text) => text,
                Message::Close(_) => bail!("The Codex server closed the connection"),
                _ => continue,
            };
            let mut answer: Value = serde_json::from_str(&text)?;
            if answer["id"] == self.last && answer.get("method").is_none() {
                return Ok(answer.get_mut("result").map(Value::take));
            }
        }
    }

    /// The terminals' conversations it has loaded.
    fn loaded(&mut self) -> Result<Vec<Loaded>> {
        let mut loaded = Vec::new();
        let mut refused = Vec::new();
        for id in self.ids()? {
            match self.read(&id)? {
                Read::Root(one) => loaded.push(one),
                Read::Other => {}
                Read::Refused => refused.push(id),
            }
        }
        // One let go while asked is gone; one still there is not known, and
        // may be any terminal's.
        if !refused.is_empty() {
            let still = self.ids()?;
            ensure!(
                !refused.iter().any(|id| still.contains(id)),
                "The Codex server does not say what a conversation it runs is"
            );
        }
        Ok(loaded)
    }

    fn ids(&mut self) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let page = self
                .call("thread/loaded/list", json!({"cursor": cursor}))?
                .context("The Codex server lists no conversations")?;
            let listed = page["data"]
                .as_array()
                .context("The Codex server's list is not one")?;
            ids.extend(listed.iter().filter_map(Value::as_str).map(str::to_owned));
            ensure!(ids.len() <= MAX_LOADED, "Too many conversations are loaded");
            cursor = page["nextCursor"].clone();
            if cursor.is_null() || listed.is_empty() {
                return Ok(ids);
            }
        }
    }

    fn read(&mut self, id: &str) -> Result<Read> {
        let Some(answer) = self.call("thread/read", json!({"threadId": id}))? else {
            return Ok(Read::Refused);
        };
        let thread = &answer["thread"];
        if thread["ephemeral"] == true || !thread["parentThreadId"].is_null() {
            return Ok(Read::Other);
        }
        let status = self.call(
            "mcpServerStatus/list",
            json!({"threadId": id, "serverName": TERMINAL_MCP, "detail": "toolsAndAuthOnly"}),
        )?;
        let Some(status) = status else {
            return Ok(Read::Refused);
        };
        let port = status["data"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|server| server["name"] == TERMINAL_MCP)
            .and_then(|server| loopback_port(server["httpUrl"].as_str()?));
        Ok(Read::Root(Loaded {
            id: id.to_owned(),
            port,
            transcript: thread["path"]
                .as_str()
                .map(PathBuf::from)
                .filter(|path| path.is_file()),
        }))
    }
}

/// The port of `http://127.0.0.1:PORT/…`.
fn loopback_port(url: &str) -> Option<u16> {
    let (host, _) = url.strip_prefix("http://")?.split_once('/')?;
    host.strip_prefix("127.0.0.1:")?.parse().ok()
}

#[cfg(test)]
mod tests;
