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

#[cfg(test)]
use super::session::CALLER;
use super::{Allow, Gateway, session};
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

/// How long a bridge has to name its agent.
const NAME_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);

/// The caller token of a bridge's first line, if that is what it is.
fn caller(line: &[u8]) -> Option<String> {
    session::caller_line(line).flatten()
}

/// The worker's end, for the socket of `target` (one socket per target: the
/// target is never a name the client sends). The bridge's first line must be
/// the caller token of a live agent of that very target, which `confirm`
/// checks; anything else ends the connection before any MCP, and nothing
/// reaches the gateway. Then `connect` opens the gateway, `target` is named
/// on its first frame, and lines pass both ways until either ends.
pub fn pass(
    bridge: UnixStream,
    connect: &dyn Fn() -> Result<UnixStream>,
    target: &Target,
    confirm: &(dyn Fn(&str) -> bool + Sync),
) -> Result<()> {
    bridge.set_read_timeout(Some(NAME_WITHIN))?;
    let mut reader = BufReader::new(bridge.try_clone()?);
    let mut first = Vec::new();
    let refuse = |why: &str| {
        let _ = bridge.shutdown(std::net::Shutdown::Both);
        anyhow::anyhow!("{}: {why}", target.id)
    };
    if (&mut reader)
        .take(MAX_LINE + 1)
        .read_until(b'\n', &mut first)?
        == 0
    {
        return Ok(());
    }
    let Some(token) = caller(&first) else {
        return Err(refuse("a session did not name its agent first; refused"));
    };
    if !confirm(&token) {
        return Err(refuse(
            "a session's caller token names no running agent of this target; refused",
        ));
    }
    bridge.set_read_timeout(None)?;
    let mut upstream = connect()?;
    write_frame(&mut upstream, &target.first(), &[])?;
    // The gateway is told the agent only now that its worker confirmed it.
    upstream.write_all(&first)?;
    upstream.flush()?;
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
    // The bridge's lines are read whole: the agent is named once, first.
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
            // Any later naming, however it is spelled, is dropped.
            if session::caller_line(&line).is_some() {
                continue;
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
                    let mut buffer = Vec::new();
                    let _ = far.read_to_end(&mut buffer);
                    kept.lock().unwrap().extend(buffer);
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
            let refused = pass(far, &*connect, &target(id), &confirm);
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
        pass(far, &*connect, &target("agents"), &confirm).unwrap();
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
        assert!(pass(far, &*connect, &target("agents"), &confirm).is_err());
        assert!(!opened.load(std::sync::atomic::Ordering::SeqCst));
        assert!(heard.lock().unwrap().is_empty());
    }

    fn wait_until(mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "timed out");
            std::thread::sleep(std::time::Duration::from_millis(20)); // sleep-ok: polling a stub
        }
    }
}
