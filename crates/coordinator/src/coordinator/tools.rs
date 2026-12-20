//! The coordinator's library (docs/skills-and-tools.md): a worker's pipes to
//! its tools plugin, which `[plugins.tools]` of `coordinator.toml` runs. The
//! coordinator joins each to one of the plugin's two sockets after one line
//! it writes itself, `{"from": WORKER}`, the worker as the registry names it.
//! Only bytes pass: what the workers and the plugin say to each other is
//! theirs. `provide` is any process of a worker's account, so it serves the
//! manifest and files only; `library` is opened by a worker's own control
//! method after the owner decided there, and the plugin takes it from this
//! process alone.
use super::{link::Link, serve::Coordinator};
use serde_json::json;
use std::{path::PathBuf, sync::Arc};

/// What a worker's pipe names: `tools:coordinator`, with the socket below.
pub const COORDINATOR: &str = "coordinator";

/// The plugin's socket `name` (`provide` or `library`), in its state.
fn socket_of(name: &str) -> Option<PathBuf> {
    let file = match name {
        "provide" => "provide.sock",
        "library" => "library.sock",
        _ => return None,
    };
    Some(
        super::plugins::state_home()
            .join("vendetta/tools")
            .join(file),
    )
}

fn header(from: &str) -> Vec<u8> {
    let mut line = json!({ "from": from }).to_string().into_bytes();
    line.push(b'\n');
    line
}

/// Worker `id`'s pipe `s` on `link`, asking for `provider`'s `socket`.
pub fn pipe(
    coordinator: &Coordinator,
    id: &str,
    link: &Arc<Link>,
    s: u32,
    provider: &str,
    socket: &str,
) {
    let Some((_, from, _)) = coordinator
        .router
        .all()
        .into_iter()
        .find(|(worker, _, _)| worker == id)
    else {
        return link.refuse_pipe(s, "Not linked");
    };
    if provider != COORDINATOR {
        return link.refuse_pipe(s, "Only the coordinator has a library");
    }
    let Some(path) = socket_of(socket) else {
        return link.refuse_pipe(s, "No such socket");
    };
    link.join_pipe_with(s, path, header(&from));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_reaches_two_sockets_and_no_other() {
        assert!(
            socket_of("provide")
                .unwrap()
                .ends_with("tools/provide.sock")
        );
        assert!(
            socket_of("library")
                .unwrap()
                .ends_with("tools/library.sock")
        );
        for name in ["", "x", "../provide", "provide.sock"] {
            assert!(socket_of(name).is_none());
        }
        assert_eq!(header("laptop"), b"{\"from\":\"laptop\"}\n");
    }
}
