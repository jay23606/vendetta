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

use super::{Allow, Gateway, session};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, RwLock},
    thread,
};
#[cfg(test)]
use vendetta_library::mcp_bridge::CALLER;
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
    // A stale first frame leaves the gate as the newer rules made it.
    let (gate, _) = gateway.apply_rules(&id, allow, generation_of(relay));
    session::serve(stream, reader, gate, gateway.clone())
}

/// What the owner leaves out for their own agents (`skip`) is the host's
/// alone: a sandbox or a person gets what it was picked.
pub fn skips_for(host: bool, skip: &[String]) -> Vec<String> {
    if host { skip.to_vec() } else { Vec::new() }
}

/// The generation a relay frame carries: later rules have a larger one.
pub fn generation_of(relay: &Value) -> u64 {
    relay["gen"].as_u64().unwrap_or(0)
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
    /// The frame naming the target's rules; `generation` orders it against
    /// the others the gateway hears of this target.
    fn frame(&self, generation: u64) -> Value {
        json!({"relay": {
            "target": self.id,
            "allow": if self.all { json!("all") } else { json!(self.allow) },
            "skip": self.skip,
            "gen": generation,
        }})
    }
}

/// How long a bridge has to name its agent.
const NAME_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);
/// The longest naming line: a caller token is 1 KiB at most.
const MAX_NAMING: u64 = 4096;
/// How long a write to the gateway may block before its session ends.
const WRITE_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// The caller token of a bridge's first line, if that is what it is.
fn caller(line: &[u8]) -> Option<String> {
    if is_relay_frame(line) {
        return None;
    }
    session::caller_line(line).flatten()
}

/// Whether a bridge's line is a relay frame, which only the worker sends:
/// every line is parsed, so no escape hides one.
fn is_relay_frame(line: &[u8]) -> bool {
    serde_json::from_slice::<Value>(line).is_ok_and(|message| message.get("relay").is_some())
}

/// Microseconds since the epoch: the generations' common clock.
fn clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_micros() as u64)
}

/// What a target's relay says now, with the generation of that change; read
/// when a session starts. A later change has a larger generation, which the
/// gateway checks, so a frame that arrives late never undoes a revoke.
#[derive(Debug)]
pub struct Rules(RwLock<(Target, u64)>);

impl Rules {
    pub fn new(target: Target) -> Arc<Self> {
        // From the clock, as `set` goes on: a restarted plugin's first rules are later than any
        // the gateway heard before it went.
        Arc::new(Self(RwLock::new((target, clock()))))
    }

    pub fn get(&self) -> (Target, u64) {
        self.0.read().unwrap().clone()
    }

    /// Takes `now`; its new generation when it differs from what was held.
    pub fn set(&self, now: &Target) -> Option<u64> {
        let mut held = self.0.write().unwrap();
        if held.0 == *now {
            return None;
        }
        // Strictly later, and later than any a restarted plugin gave before.
        held.1 = clock().max(held.1 + 1);
        held.0 = now.clone();
        Some(held.1)
    }
}

/// A session's write side, shared with its senders, and the end that closes it.
type Open = (Arc<Mutex<UnixStream>>, UnixStream);

/// The gateway-side writers of a target's open sessions, so a change in
/// what the target may use reaches them.
#[derive(Clone, Default)]
pub struct Sessions(Arc<Mutex<(bool, Vec<Open>)>>);

impl Sessions {
    /// `end` is the same socket, to end it without waiting for the writer.
    /// Refused, with the socket shut, once the target is closed: a session
    /// that was still starting when it went never outlives it.
    fn add(&self, writer: &Arc<Mutex<UnixStream>>, end: UnixStream) -> Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.0 {
            let _ = end.shutdown(std::net::Shutdown::Both);
            anyhow::bail!("The target is gone");
        }
        state.1.push((writer.clone(), end));
        Ok(())
    }

    fn remove(&self, writer: &Arc<Mutex<UnixStream>>) {
        self.0
            .lock()
            .unwrap()
            .1
            .retain(|(open, _)| !Arc::ptr_eq(open, writer));
    }

    /// Tells every open session what its target may use now, each from a
    /// thread of its own (a stalled one holds up no other, and the gateway
    /// takes the newest generation whatever order they arrive in): a
    /// session that can't be told ends.
    pub fn tell(&self, target: &Target, generation: u64) {
        let mut frame = target.frame(generation).to_string().into_bytes();
        frame.push(b'\n');
        let writers: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .1
            .iter()
            .map(|(w, _)| w.clone())
            .collect();
        for writer in writers {
            let frame = frame.clone();
            thread::spawn(move || {
                let mut stream = writer.lock().unwrap();
                if stream
                    .write_all(&frame)
                    .and_then(|()| stream.flush())
                    .is_err()
                {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
            });
        }
    }

    /// Ends every open session: its target is gone.
    pub fn close(&self) {
        let mut state = self.0.lock().unwrap();
        state.0 = true;
        for (_, end) in state.1.drain(..) {
            let _ = end.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl Target {
    /// A person's sandbox is served for the admin, but its agents' tokens are
    /// signed by the person's worker: no caller of it can be confirmed here,
    /// so its sessions go on with none.
    fn confirms_callers(&self) -> bool {
        !self.id.starts_with("instance:")
    }
}

/// The worker's end, for the socket of a target (one socket per target: the
/// target is never a name the client sends). The bridge's first line must be
/// the caller token of a live agent of that very target, which `confirm`
/// checks; anything else ends the connection before any MCP, and nothing
/// reaches the gateway. A target whose agents can't be confirmed here goes on
/// with no caller, none ever forwarded. Then `connect` opens the gateway, the
/// target's rules are named on its first frame, and lines pass both ways
/// until either ends. A change of the rules while the session is open is told
/// to the gateway; a bridge's own relay frame is dropped.
pub fn pass(
    bridge: UnixStream,
    connect: &dyn Fn() -> Result<UnixStream>,
    rules: &Rules,
    confirm: &(dyn Fn(&str) -> bool + Sync),
    sessions: &Sessions,
) -> Result<()> {
    pass_naming_within(bridge, connect, rules, confirm, sessions, NAME_WITHIN)
}

/// [`pass`], the naming given `naming` to come whole.
fn pass_naming_within(
    bridge: UnixStream,
    connect: &dyn Fn() -> Result<UnixStream>,
    rules: &Rules,
    confirm: &(dyn Fn(&str) -> bool + Sync),
    sessions: &Sessions,
    naming: std::time::Duration,
) -> Result<()> {
    let target = rules.get().0;
    let confirming = target.confirms_callers();
    // The naming comes whole within its time, however slowly it trickles.
    let cut = if confirming {
        let end = bridge.try_clone()?;
        Some(vendetta_protocol_rt::bounded::CutOff::after(
            naming,
            move || {
                let _ = end.shutdown(std::net::Shutdown::Both);
            },
        )?)
    } else {
        None
    };
    let mut reader = BufReader::new(bridge.try_clone()?);
    let mut first = Vec::new();
    let refuse = |why: &str| {
        let _ = bridge.shutdown(std::net::Shutdown::Both);
        anyhow::anyhow!("{}: {why}", target.id)
    };
    let read = (&mut reader)
        .take(if confirming { MAX_NAMING } else { MAX_LINE + 1 })
        .read_until(b'\n', &mut first);
    if cut.is_some_and(vendetta_protocol_rt::bounded::CutOff::done) {
        return Err(refuse("a session did not name its agent in time; refused"));
    }
    if read? == 0 {
        return Ok(());
    }
    if first.len() as u64 > MAX_LINE {
        return Err(refuse("a message over 4 MiB"));
    }
    // A line with no end is no line: the next frame would be glued to it.
    if !first.ends_with(b"\n") {
        return Err(refuse("a first line with no end; refused"));
    }
    // What goes to the gateway after the rules: the caller line, or for a
    // target with none the session's first line unless it is a naming.
    let mut pending = None;
    if confirming {
        let Some(token) = caller(&first) else {
            return Err(refuse("a session did not name its agent first; refused"));
        };
        if !confirm(&token) {
            return Err(refuse(
                "a session's caller token names no running agent of this target; refused",
            ));
        }
        pending = Some(first);
    } else if session::caller_line(&first).is_none() && !is_relay_frame(&first) {
        pending = Some(first);
    }
    bridge.set_read_timeout(None)?;
    let upstream = connect()?;
    // The gateway's read timeout is for its own calls; a session idles.
    upstream.set_read_timeout(None)?;
    upstream.set_write_timeout(Some(WRITE_WITHIN))?;
    let mut back = upstream.try_clone()?;
    let upstream_end = upstream.try_clone()?;
    let writer = Arc::new(Mutex::new(upstream));
    // Registered first, and the writer held until the first lines are written: nothing goes to a
    // target that closed, and a rule change made meanwhile is sent after them, never before.
    let mut first_writes = writer.lock().unwrap();
    sessions.add(&writer, upstream_end.try_clone()?)?;
    // The rules as they are now, after the confirmation took its time: a
    // revoke made meanwhile is the one the gateway hears.
    let (now, generation) = rules.get();
    write_frame(&mut *first_writes, &now.frame(generation), &[])?;
    // The gateway is told the agent only now that its worker confirmed it,
    // and before the session can be written to by anything else.
    if let Some(line) = &pending {
        first_writes.write_all(line)?;
        first_writes.flush()?;
    }
    drop(first_writes);
    let send = |bytes: &[u8]| -> Result<()> {
        let mut stream = writer.lock().unwrap();
        stream.write_all(bytes)?;
        stream.flush()?;
        Ok(())
    };
    // Rules changed before it was registered to hear of changes: told now.
    let started = (|| -> Result<()> {
        let (later, later_generation) = rules.get();
        if later_generation != generation {
            send(format!("{}\n", later.frame(later_generation)).as_bytes())?;
        }
        Ok(())
    })();
    let mut forward = bridge.try_clone()?;
    // A bridge that stops reading is cut, not waited for.
    forward.set_write_timeout(Some(WRITE_WITHIN))?;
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
    // The bridge's lines are read whole: the agent is named once, first.
    let mut line = Vec::new();
    let result = started.and_then(|()| {
        loop {
            line.clear();
            let read = (&mut reader)
                .take(MAX_LINE + 1)
                .read_until(b'\n', &mut line)?;
            if read == 0 {
                return Ok(());
            }
            ensure!(line.len() as u64 <= MAX_LINE, "A message over 4 MiB");
            // Any later naming, however it is spelled, and any relay frame, is dropped.
            if session::caller_line(&line).is_some() || is_relay_frame(&line) {
                continue;
            }
            send(&line)?;
        }
    });
    sessions.remove(&writer);
    let _ = upstream_end.shutdown(std::net::Shutdown::Both);
    let _ = bridge_end.shutdown(std::net::Shutdown::Both);
    let _ = copier.join();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str) -> Target {
        Target {
            id: id.into(),
            allow: Vec::new(),
            all: id == "agents",
            skip: Vec::new(),
        }
    }

    /// What a gateway would hear, kept; the test's connect hands out its end.
    type Gateway = (
        std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        std::sync::Arc<dyn Fn() -> Result<UnixStream> + Send + Sync>,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    );

    fn gateway() -> Gateway {
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let opened = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (kept, was) = (heard.clone(), opened.clone());
        let connect: std::sync::Arc<dyn Fn() -> Result<UnixStream> + Send + Sync> =
            std::sync::Arc::new(move || {
                was.store(true, std::sync::atomic::Ordering::SeqCst);
                let (near, mut far) = UnixStream::pair()?;
                let kept = kept.clone();
                thread::spawn(move || {
                    let mut buffer = [0u8; 4096];
                    while let Ok(read) = far.read(&mut buffer) {
                        if read == 0 {
                            break;
                        }
                        kept.lock().unwrap().extend(&buffer[..read]);
                    }
                });
                Ok(near)
            });
        (heard, connect, opened)
    }

    /// A host agent's token, on the sockets of a sandbox and of a person.
    #[test]
    fn a_host_agents_token_is_refused_on_another_targets_socket() {
        // The worker knows one live agent, of the host.
        let confirm_for =
            |id: String| move |token: &str| id == "agents" && token == "vc1.host-agent";
        for id in ["sandbox:shop", "person:ana"] {
            let (bridge, far) = UnixStream::pair().unwrap();
            let (heard, connect, opened) = gateway();
            let mut bridge = bridge;
            let line =
                json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "vc1.host-agent"}});
            writeln!(bridge, "{line}").unwrap();
            writeln!(
                bridge,
                r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#
            )
            .unwrap();
            let confirm = confirm_for(id.to_owned());
            let refused = pass(
                far,
                &*connect,
                &Rules::new(target(id)),
                &confirm,
                &Sessions::default(),
            );
            assert!(refused.unwrap_err().to_string().contains("refused"), "{id}");
            // The gateway was never opened, and the bridge hears the end.
            let mut rest = Vec::new();
            let _ = bridge.read_to_end(&mut rest);
            assert!(rest.is_empty());
            // The gateway was not even opened.
            assert!(!opened.load(std::sync::atomic::Ordering::SeqCst), "{id}");
            assert!(heard.lock().unwrap().is_empty(), "{id}");
        }
        // The same token on the host's own socket is taken, and MCP follows it.
        let (bridge, far) = UnixStream::pair().unwrap();
        let (heard, connect, _) = gateway();
        let mut writer = bridge.try_clone().unwrap();
        let line =
            json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "vc1.host-agent"}});
        writeln!(writer, "{line}").unwrap();
        writeln!(
            writer,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#
        )
        .unwrap();
        writeln!(writer, "{line}").unwrap();
        // Spelled with JSON escapes, it is the same naming, and dropped too.
        writeln!(
            writer,
            r#"{{"jsonrpc":"2.0","method":"notifications\/vendetta\/caller","params":{{"token":"vc1.spoof"}}}}"#
        )
        .unwrap();
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        let confirm = confirm_for("agents".to_owned());
        pass(
            far,
            &*connect,
            &Rules::new(target("agents")),
            &confirm,
            &Sessions::default(),
        )
        .unwrap();
        wait_until(|| String::from_utf8_lossy(&heard.lock().unwrap()).contains("tools/list"));
        let text = String::from_utf8_lossy(&heard.lock().unwrap()).into_owned();
        assert!(
            text.starts_with(r#"{"relay":"#) || text.contains(r#""relay""#),
            "{text}"
        );
        // The agent is named once, first: a second naming is dropped.
        assert_eq!(text.matches(CALLER).count(), 1, "{text}");
        assert!(!text.contains("vc1.spoof"), "{text}");
    }

    #[test]
    fn a_session_that_does_not_name_its_agent_first_is_refused() {
        let (mut bridge, far) = UnixStream::pair().unwrap();
        let (heard, connect, opened) = gateway();
        writeln!(
            bridge,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize"}}"#
        )
        .unwrap();
        let confirm = |_: &str| true;
        assert!(
            pass(
                far,
                &*connect,
                &Rules::new(target("agents")),
                &confirm,
                &Sessions::default()
            )
            .is_err()
        );
        assert!(!opened.load(std::sync::atomic::Ordering::SeqCst));
        assert!(heard.lock().unwrap().is_empty());
    }

    #[test]
    fn a_persons_sandbox_goes_on_without_a_caller_whatever_its_bridge_sends() {
        let id = "instance:ana/sandbox:shop";
        for first in [
            json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "vc1.hers"}}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        ] {
            let (bridge, far) = UnixStream::pair().unwrap();
            let (heard, connect, _) = gateway();
            let mut writer = bridge.try_clone().unwrap();
            writeln!(writer, "{first}").unwrap();
            writeln!(
                writer,
                r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call"}}"#
            )
            .unwrap();
            writer.shutdown(std::net::Shutdown::Write).unwrap();
            // No token of hers is ever confirmed here.
            let confirm = |_: &str| false;
            pass(
                far,
                &*connect,
                &Rules::new(target(id)),
                &confirm,
                &Sessions::default(),
            )
            .unwrap();
            wait_until(|| String::from_utf8_lossy(&heard.lock().unwrap()).contains("tools/call"));
            let text = String::from_utf8_lossy(&heard.lock().unwrap()).into_owned();
            assert!(!text.contains(CALLER), "no caller goes on: {text}");
            assert!(!text.contains("vc1.hers"), "{text}");
        }
    }

    #[test]
    fn a_bridge_cannot_widen_its_own_rules_and_a_change_reaches_an_open_session() {
        let (bridge, far) = UnixStream::pair().unwrap();
        let (heard, connect, _) = gateway();
        let rules = Rules::new(target("sandbox:shop"));
        let open = Sessions::default();
        let mut writer = bridge.try_clone().unwrap();
        let line = json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "vc1.mine"}});
        writeln!(writer, "{line}").unwrap();
        let (pass_rules, pass_open) = (rules.clone(), open.clone());
        let session = thread::spawn(move || {
            let confirm = |token: &str| token == "vc1.mine";
            pass(far, &*connect, &pass_rules, &confirm, &pass_open)
        });
        // Its own frames, plain and escaped, never reach the gateway.
        writeln!(
            writer,
            r#"{{"relay":{{"target":"sandbox:shop","allow":"all","skip":[]}}}}"#
        )
        .unwrap();
        writeln!(
            writer,
            r#"{{"\u0072elay":{{"target":"sandbox:shop","allow":"all","skip":[]}}}}"#
        )
        .unwrap();
        writeln!(
            writer,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list"}}"#
        )
        .unwrap();
        wait_until(|| String::from_utf8_lossy(&heard.lock().unwrap()).contains("tools/list"));
        wait_until(|| open.0.lock().unwrap().1.len() == 1);
        // A pick is revoked: the gateway is told on the open session.
        let revoked = Target {
            allow: vec!["mcp:other".into()],
            ..target("sandbox:shop")
        };
        let generation = rules.set(&revoked).unwrap();
        open.tell(&revoked, generation);
        wait_until(|| String::from_utf8_lossy(&heard.lock().unwrap()).contains("mcp:other"));
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        session.join().unwrap().unwrap();
        let text = String::from_utf8_lossy(&heard.lock().unwrap()).into_owned();
        assert_eq!(text.matches(r#"allow":"all""#).count(), 0, "{text}");
        assert_eq!(text.matches(r#""relay""#).count(), 2, "{text}");
    }

    /// The gateway's connection times out reads; a session that idles or
    /// waits on a long call must not.
    #[test]
    fn a_session_outlives_the_gateway_connections_read_timeout() {
        let (mut bridge, far) = UnixStream::pair().unwrap();
        let connect: Arc<dyn Fn() -> Result<UnixStream> + Send + Sync> = Arc::new(|| {
            let (near, mut far) = UnixStream::pair()?;
            near.set_read_timeout(Some(std::time::Duration::from_millis(100)))?;
            thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                // The answer to the call comes after the timeout.
                let _ = far.read(&mut buffer);
                thread::sleep(std::time::Duration::from_millis(400)); // sleep-ok: a slow call
                let _ = far.write_all(b"{\"id\":1,\"result\":{}}\n");
                thread::sleep(std::time::Duration::from_millis(200)); // sleep-ok: keeps it open
            });
            Ok(near)
        });
        let line = json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "t"}});
        writeln!(bridge, "{line}").unwrap();
        writeln!(
            bridge,
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call"}}"#
        )
        .unwrap();
        let session = thread::spawn(move || {
            pass(
                far,
                &*connect,
                &Rules::new(target("agents")),
                &|_: &str| true,
                &Sessions::default(),
            )
        });
        let mut answer = String::new();
        BufReader::new(bridge.try_clone().unwrap())
            .read_line(&mut answer)
            .unwrap();
        assert!(answer.contains("result"), "{answer:?}");
        let _ = bridge.shutdown(std::net::Shutdown::Both);
        let _ = session.join();
    }

    #[test]
    fn a_first_line_over_the_limit_is_refused_on_a_target_that_names_no_caller() {
        let (mut bridge, far) = UnixStream::pair().unwrap();
        let (heard, connect, _) = gateway();
        thread::spawn(move || {
            let big = vec![b'a'; MAX_LINE as usize + 10];
            let _ = bridge.write_all(&big);
            let _ = bridge.write_all(b"\n");
        });
        let result = pass(
            far,
            &*connect,
            &Rules::new(target("instance:bob/sandbox:shop")),
            &|_: &str| true,
            &Sessions::default(),
        );
        assert!(result.is_err());
        assert!(heard.lock().unwrap().is_empty());
    }

    #[test]
    fn a_first_line_with_no_end_is_refused_and_a_session_added_after_close_is_shut() {
        // The naming padded to the limit with no newline is no line.
        let (mut bridge, far) = UnixStream::pair().unwrap();
        let (heard, connect, _) = gateway();
        let line = json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "vc1.mine"}})
            .to_string();
        let mut padded = line.into_bytes();
        padded.resize(MAX_NAMING as usize, b' ');
        bridge.write_all(&padded).unwrap();
        bridge.shutdown(std::net::Shutdown::Write).unwrap();
        let refused = pass(
            far,
            &*connect,
            &Rules::new(target("sandbox:shop")),
            &|_: &str| true,
            &Sessions::default(),
        );
        assert!(refused.unwrap_err().to_string().contains("no end"));
        assert!(heard.lock().unwrap().is_empty());
        // A session registered after its target closed is shut, not kept.
        let sessions = Sessions::default();
        sessions.close();
        let (near, other) = UnixStream::pair().unwrap();
        let writer = Arc::new(Mutex::new(near));
        assert!(sessions.add(&writer, other.try_clone().unwrap()).is_err());
        let mut byte = [0u8; 1];
        assert_eq!(std::io::Read::read(&mut &other, &mut byte).unwrap(), 0);
    }

    #[test]
    fn rules_changed_while_a_caller_is_confirmed_are_the_ones_the_gateway_hears() {
        let (bridge, far) = UnixStream::pair().unwrap();
        let (heard, connect, _) = gateway();
        let rules = Rules::new(Target {
            allow: vec!["mcp:old".into()],
            ..target("sandbox:shop")
        });
        let mut writer = bridge.try_clone().unwrap();
        let line = json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "vc1.mine"}});
        writeln!(writer, "{line}").unwrap();
        writer.shutdown(std::net::Shutdown::Write).unwrap();
        // The revoke lands while the worker is still confirming the agent.
        let revoking = rules.clone();
        let confirm = move |_: &str| {
            revoking.set(&target("sandbox:shop"));
            true
        };
        pass(far, &*connect, &rules, &confirm, &Sessions::default()).unwrap();
        wait_until(|| String::from_utf8_lossy(&heard.lock().unwrap()).contains(CALLER));
        let text = String::from_utf8_lossy(&heard.lock().unwrap()).into_owned();
        assert!(
            !text.contains("mcp:old"),
            "the stale rules never reached it: {text}"
        );
        // The caller line comes right after the rules, before anything else.
        assert!(
            text.find("relay").unwrap() < text.find(CALLER).unwrap(),
            "{text}"
        );
    }

    #[test]
    fn what_the_owner_leaves_out_for_their_own_agents_is_the_hosts_alone() {
        let skip = vec!["mcp:one".to_owned()];
        assert_eq!(skips_for(true, &skip), skip);
        assert!(skips_for(false, &skip).is_empty());
    }

    #[test]
    fn a_closed_target_ends_its_open_sessions() {
        let (mut bridge, far) = UnixStream::pair().unwrap();
        let (_, connect, _) = gateway();
        let rules = Rules::new(target("sandbox:shop"));
        let open = Sessions::default();
        let line = json!({"jsonrpc": "2.0", "method": CALLER, "params": {"token": "t"}});
        writeln!(bridge, "{line}").unwrap();
        let (pass_rules, pass_open) = (rules.clone(), open.clone());
        let session =
            thread::spawn(move || pass(far, &*connect, &pass_rules, &|_: &str| true, &pass_open));
        wait_until(|| open.0.lock().unwrap().1.len() == 1);
        open.close();
        let _ = session.join();
        let mut rest = Vec::new();
        let _ = bridge.read_to_end(&mut rest);
        assert!(open.0.lock().unwrap().1.is_empty());
    }

    #[test]
    fn a_later_generation_is_larger_whatever_the_clock_does() {
        let rules = Rules::new(target("sandbox:shop"));
        let first = rules.set(&Target {
            allow: vec!["mcp:a".into()],
            ..target("sandbox:shop")
        });
        let second = rules.set(&target("sandbox:shop"));
        assert!(second > first && first.is_some());
        assert_eq!(rules.set(&target("sandbox:shop")), None);
    }

    /// A bridge trickling its naming a byte at a time is cut off by the
    /// naming's deadline, not kept open by each byte.
    #[test]
    fn a_trickled_naming_is_cut_off_by_its_deadline() {
        let (mut bridge, far) = UnixStream::pair().unwrap();
        let (_, connect, opened) = gateway();
        thread::spawn(move || {
            for _ in 0..100 {
                if bridge.write_all(b" ").is_err() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50)); // sleep-ok: a trickling peer
            }
        });
        let started = std::time::Instant::now();
        let confirm = |_: &str| true;
        let refused = pass_naming_within(
            far,
            &*connect,
            &Rules::new(target("agents")),
            &confirm,
            &Sessions::default(),
            std::time::Duration::from_millis(300),
        );
        assert!(refused.unwrap_err().to_string().contains("in time"));
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        assert!(!opened.load(std::sync::atomic::Ordering::SeqCst));
    }

    fn wait_until(mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(20)); // sleep-ok: polling a stub
        }
    }
}
