//! Which conversation each terminal shows, against a stand-in for Codex
//! 0.179's shared server that answers its control socket in its format.
//! It and the terminals are this test binary, run again as [`stand_in`].

use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    process::{Child, Stdio},
};

/// What a stand-in process is: `server`, `terminal`, or `quiet`.
const ROLE: &str = "VENDETTA_TEST_CODEX";
/// The file the stand-in server reads its loaded conversations from, for
/// each request.
const THREADS: &str = "threads.json";

/// Not a test: a stand-in Codex process, until its standard input ends.
#[test]
#[ignore]
fn stand_in() {
    let Some(role) = std::env::var_os(ROLE) else {
        return;
    };
    let _port = match role.to_str().unwrap() {
        "server" => {
            let home = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
            let listener = UnixListener::bind(home.join(SOCKET)).unwrap();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let _ = serve(stream.unwrap(), &home.join(THREADS));
                }
            });
            None
        }
        "terminal" => {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            println!("port {}", listener.local_addr().unwrap().port());
            Some(listener)
        }
        _ => None,
    };
    println!("ready");
    std::io::stdout().flush().unwrap();
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// Answers one connection as 0.179 does, from the conversations in `threads`.
fn serve(stream: UnixStream, threads: &Path) -> Result<()> {
    let mut socket = tungstenite::accept(stream).map_err(|_| anyhow::anyhow!("no handshake"))?;
    // It says this unasked.
    let unasked =
        json!({"method": "remoteControl/status/changed", "params": {"status": "disabled"}});
    socket_send(&mut socket, &unasked)?;
    loop {
        let Message::Text(text) = socket.read()? else {
            continue;
        };
        let request: Value = serde_json::from_str(&text)?;
        if request.get("id").is_none() {
            continue;
        }
        let known: Vec<Value> = serde_json::from_slice(&std::fs::read(threads)?)?;
        let asked = &request["params"]["threadId"];
        let thread = known.iter().find(|thread| thread["id"] == *asked);
        let result = match request["method"].as_str().unwrap() {
            "initialize" => Some(json!({"userAgent": "codex-tui/0.179.0"})),
            "thread/loaded/list" => Some(json!({
                "data": known.iter().map(|thread| &thread["id"]).collect::<Vec<_>>(),
                "nextCursor": null,
            })),
            "thread/read" => thread
                .filter(|thread| thread["refused"] != true)
                .map(|thread| {
                    json!({"thread": {
                        "id": thread["id"], "sessionId": thread["id"], "preview": "",
                        "ephemeral": thread["ephemeral"] == true,
                        "parentThreadId": thread["parent"], "source": "vscode",
                        "status": {"type": "idle"}, "path": thread["path"], "turns": [],
                    }})
                }),
            "mcpServerStatus/list" => thread.map(|thread| {
                let entry = json!({
                    "name": "codex_tui", "tools": {}, "resources": [], "authStatus": "unsupported",
                    "runtimeStatus": "connected",
                    "httpUrl": format!("http://127.0.0.1:{}/mcp", thread["port"]),
                });
                let listed = !thread["port"].is_null();
                json!({"data": listed.then_some(entry).into_iter().collect::<Vec<_>>(), "nextCursor": null})
            }),
            other => panic!("not a method of 0.179's asked for: {other}"),
        };
        socket_send(
            &mut socket,
            &match result {
                Some(result) => json!({"id": request["id"], "result": result}),
                None => {
                    json!({"id": request["id"], "error": {"code": -32600, "message": "thread not loaded"}})
                }
            },
        )?;
    }
}

fn socket_send(socket: &mut WebSocket<UnixStream>, value: &Value) -> Result<()> {
    Ok(socket.send(Message::text(value.to_string()))?)
}

/// A stand-in process, ended when dropped.
struct Standing {
    child: Child,
    process: Process,
    port: Option<u16>,
}

impl Drop for Standing {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A `CODEX_HOME` with its shared server.
struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        // A socket's path is short, macOS's own temporary folder is not.
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        std::fs::create_dir_all(dir.path().join(SOCKET).parent().unwrap()).unwrap();
        let home = Self { dir };
        home.load(&[]);
        home
    }

    /// The conversations the server has loaded from now on.
    fn load(&self, threads: &[Value]) {
        let next = self.dir.path().join("next.json");
        std::fs::write(&next, serde_json::to_vec(threads).unwrap()).unwrap();
        std::fs::rename(next, self.dir.path().join(THREADS)).unwrap();
    }

    fn start(&self, role: &str) -> Standing {
        self.start_holding(role, None)
    }

    /// A stand-in `role` that holds `open` open.
    fn start_holding(&self, role: &str, open: Option<&Path>) -> Standing {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "server::tests::stand_in",
                "--ignored",
                "--nocapture",
            ])
            .env(ROLE, role)
            .env("CODEX_HOME", self.dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(match open {
                Some(path) => std::fs::File::options()
                    .append(true)
                    .create(true)
                    .open(path)
                    .unwrap()
                    .into(),
                None => Stdio::null(),
            });
        let mut child = command.spawn().unwrap();
        let mut port = None;
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line.unwrap();
            if let Some((_, said)) = line.split_once("port ") {
                port = said.trim().parse().ok();
            }
            if line.ends_with("ready") {
                break;
            }
        }
        let pid = child.id();
        Standing {
            child,
            process: Process {
                pid,
                start: process::process_start(pid),
            },
            port,
        }
    }

    /// The rollout of conversation `id`, written as its first prompt does.
    fn rollout(&self, id: &str) -> PathBuf {
        let path = self
            .dir
            .path()
            .join(format!("rollout-2026-12-22T01-19-04-{id}.jsonl"));
        std::fs::write(&path, "{}\n").unwrap();
        path
    }
}

fn thread(id: &str, port: Option<u16>, path: &Path) -> Value {
    json!({"id": id, "port": port, "path": path})
}

fn ask(server: &Standing, terminals: &[&Standing]) -> Result<Vec<(u32, Option<Shown>)>> {
    let query = ClientsQuery {
        servers: vec![server.process.clone()],
        clients: terminals.iter().map(|one| one.process.clone()).collect(),
    };
    Ok(clients(&query)?
        .into_iter()
        .map(|client| (client.process.pid, client.shows))
        .collect())
}

fn shows(
    server: &Standing,
    terminal: &Standing,
    id: &str,
    path: Option<&Path>,
) -> (u32, Option<Shown>) {
    let shown = Shown {
        server: server.process.clone(),
        session_id: id.into(),
        transcript: path.map(Path::to_owned),
    };
    (terminal.process.pid, Some(shown))
}

#[test]
fn two_terminals_on_one_server_each_show_their_own_conversation() {
    let home = Home::new();
    let (server, first, second) = (
        home.start("server"),
        home.start("terminal"),
        home.start("terminal"),
    );
    let written = home.rollout("a");
    let unwritten = home.dir.path().join("rollout-b.jsonl");
    home.load(&[
        thread("b", second.port, &unwritten),
        thread("a", first.port, &written),
        // A sub-agent of the first's, and the conversation that titles it.
        json!({"id": "c", "port": first.port, "parent": "a", "path": null}),
        json!({"id": "d", "port": first.port, "ephemeral": true, "path": null}),
        // Another client's, opened from no terminal.
        thread("e", None, &written),
    ]);
    assert_eq!(
        ask(&server, &[&first, &second]).unwrap(),
        [
            shows(&server, &first, "a", Some(&written)),
            // Before its first prompt.
            shows(&server, &second, "b", None),
        ]
    );
}

/// After `/new` the last conversation stays loaded a minute; a terminal that
/// joined another's conversation opened none.
#[test]
fn a_terminal_whose_conversation_is_not_certain_shows_none() {
    let home = Home::new();
    let (server, first, joined) = (
        home.start("server"),
        home.start("terminal"),
        home.start("terminal"),
    );
    let (old, new) = (home.rollout("old"), home.rollout("new"));
    home.load(&[
        thread("old", first.port, &old),
        thread("new", first.port, &new),
    ]);
    assert_eq!(
        ask(&server, &[&first, &joined]).unwrap(),
        [(first.process.pid, None), (joined.process.pid, None)]
    );
    home.load(&[thread("new", first.port, &new)]);
    assert_eq!(
        ask(&server, &[&first, &joined]).unwrap(),
        [
            shows(&server, &first, "new", Some(&new)),
            (joined.process.pid, None)
        ]
    );
}

/// `--no-daemon`, and a Codex from before the server.
#[test]
fn a_terminal_that_runs_its_own_conversation_is_left_out() {
    let home = Home::new();
    let server = home.start("server");
    let rollout = home.rollout("own");
    let own = home.start_holding("terminal", Some(&rollout));
    let locks = home.dir.path().join("thread-writer-locks");
    std::fs::create_dir(&locks).unwrap();
    let starting = home.start_holding("terminal", Some(&locks.join("own.lock")));
    let older = home.start("quiet");
    home.load(&[thread("a", None, &rollout)]);
    assert_eq!(ask(&server, &[&own, &starting, &older]).unwrap(), []);
}

#[test]
fn a_pid_used_again_and_a_server_that_is_not_the_homes_show_nothing() {
    let home = Home::new();
    let (server, terminal) = (home.start("server"), home.start("terminal"));
    let rollout = home.rollout("a");
    home.load(&[thread("a", terminal.port, &rollout)]);
    // An editor's own server under the same home answers on no socket.
    let editors = home.start("quiet");
    assert_eq!(
        ask(&editors, &[&terminal]).unwrap(),
        [(terminal.process.pid, None)]
    );
    let later = |process: &Process| Process {
        start: format!("{}0", process.start),
        ..process.clone()
    };
    let query = |servers: Process, clients: Process| ClientsQuery {
        servers: vec![servers],
        clients: vec![clients],
    };
    assert_eq!(
        clients(&query(server.process.clone(), later(&terminal.process))).unwrap(),
        []
    );
    let answer = clients(&query(later(&server.process), terminal.process.clone())).unwrap();
    assert_eq!(answer[0].shows, None);
}

/// A conversation the server has but will not describe may be any terminal's.
#[test]
fn a_conversation_the_server_does_not_describe_fails_the_whole_answer() {
    let home = Home::new();
    let (server, terminal) = (home.start("server"), home.start("terminal"));
    let rollout = home.rollout("a");
    home.load(&[
        thread("a", terminal.port, &rollout),
        json!({"id": "b", "refused": true, "path": null}),
    ]);
    assert!(ask(&server, &[&terminal]).is_err());
}

#[test]
fn a_hook_is_the_terminals_whose_conversation_fired_it() {
    let home = Home::new();
    let (server, first, second) = (
        home.start("server"),
        home.start("terminal"),
        home.start("terminal"),
    );
    let rollout = home.rollout("a");
    home.load(&[
        thread("a", first.port, &rollout),
        thread("b", second.port, &rollout),
        json!({"id": "sub", "port": second.port, "parent": "b", "path": null}),
        // Its terminal has quit, and nothing listens on its port.
        thread("gone", Some(1), &rollout),
    ]);
    // Whichever name the stand-ins have, they are Codex's here.
    let processes = process::table();
    let name = processes[&first.process.pid].1.clone();
    let agents = Detect {
        names: vec![name],
        ..Detect::default()
    };
    let client =
        |id: &str| conversation_client(server.process.pid, id, &processes, &agents).unwrap();
    assert_eq!(client("a"), Some(first.process.pid));
    assert_eq!(client("b"), Some(second.process.pid));
    for none in ["sub", "gone", "unknown"] {
        assert_eq!(client(none), None, "{none}");
    }
}

#[test]
fn only_a_loopback_url_names_a_terminals_port() {
    assert_eq!(loopback_port("http://127.0.0.1:44393/mcp"), Some(44393));
    for other in [
        "http://10.0.0.1:80/mcp",
        "https://127.0.0.1:1/mcp",
        "http://127.0.0.1/mcp",
        "",
    ] {
        assert_eq!(loopback_port(other), None, "{other}");
    }
}
