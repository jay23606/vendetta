//! Whether a person is at this terminal to answer.

use std::path::Path;

/// Whether someone is at this terminal to answer: not a pipe, and not an agent whose
/// shell has a terminal of its own, told by the worker or, without one, by its program.
pub(crate) fn allowed() -> bool {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return false;
    }
    if agent_runs(std::process::id()) {
        return false;
    }
    let agent = vendetta_protocol_rt::socket_path()
        .and_then(|socket| vendetta_protocol_rt::Client::connect(&socket, "cli"))
        .and_then(|worker| worker.call("agent_key", serde_json::json!({})));
    agent.is_err()
}

/// Whether `pid` is, or is run by, a program Vendetta knows as an agent's.
fn agent_runs(pid: u32) -> bool {
    let mut plugins: Vec<String> = vendetta_plugins::shipped_with_settings()
        .map(str::to_owned)
        .collect();
    if let Ok(config) = vendetta_base::config::Config::load(None) {
        plugins.extend(vendetta_plugins::harness_plugin_names(&config.plugins));
    }
    let agents: Vec<&str> = plugins
        .iter()
        .filter_map(|name| name.strip_prefix("harness-"))
        .collect();
    let is = |word: &str| {
        Path::new(word)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| agents.contains(&name))
    };
    crate::control::methods::ancestors(pid)
        .into_iter()
        .any(|(pid, (_, name))| {
            // By its own name, or as the script a runtime such as node runs.
            let runtime = vendetta_protocol::Runtime::of(&name).is_some();
            is(&name)
                || vendetta_protocol_rt::process::command_line(pid).is_some_and(|line| {
                    line.split(|byte| *byte == 0)
                        .take(if runtime { 2 } else { 1 })
                        .any(|word| std::str::from_utf8(word).is_ok_and(is))
                })
        })
}
