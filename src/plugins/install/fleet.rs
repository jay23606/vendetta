//! `vendetta plugin fleet`: the coordinator's fleet installs, through this
//! worker (docs/coordinator.md, "Installing plugins on every worker"): those
//! waiting for the owner or failed somewhere, the owner's confirmation of one
//! for every worker, and a retry of one that failed.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use vendetta_protocol::rpc::coordinator::{
    FleetInstall, InstallState, PluginInstallConfirm, PluginInstallRetry, PluginInstalls,
};
use vendetta_protocol_rt::Client;

#[derive(Subcommand)]
pub enum Command {
    /// Fleet installs waiting for you or failed on a worker: plugin, source,
    /// commit, what it asks for, and each worker's state.
    List {
        /// Print them as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Install fleet install ID on every worker that turns it on, now and
    /// later: the coordinator pins its source and commit for every worker.
    /// From an agent, asks the owner on a card in its chat; exits 75 with the
    /// request while they have not answered.
    Confirm {
        /// The install, as `vendetta plugin fleet list` numbers it.
        id: u64,
        /// Confirm without asking, after reviewing `vendetta plugin fleet list`.
        #[arg(long)]
        yes: bool,
        /// An agent's: seconds to wait for the owner (90 by default, at most 600).
        #[arg(long, value_name = "SECONDS")]
        wait: Option<u64>,
        /// An agent's: pick up the answer to a request an earlier run printed.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
    },
    /// Have each worker that failed fleet install ID fetch and read it again.
    Retry {
        /// The install, as `vendetta plugin fleet list` numbers it.
        id: u64,
    },
}

fn worker() -> Result<Client> {
    let socket = vendetta_protocol_rt::socket_path()?;
    Client::connect(&socket, "cli")
        .context("The Vendetta worker is not running; start it with `vendetta notify start`")
}

/// Those the owner acts on: unconfirmed, or failed on some worker.
fn shown(entry: &FleetInstall) -> bool {
    !entry.confirmed || entry.workers.iter().any(failed)
}

fn failed(worker: &vendetta_protocol::rpc::coordinator::FleetInstallWorker) -> bool {
    matches!(worker.state, InstallState::Failed { .. })
}

/// A worker's state, in a few words.
fn state(state: &InstallState) -> String {
    match state {
        InstallState::NeedsConfirm => "waits for you".into(),
        InstallState::Installing => "installing".into(),
        InstallState::Installed => "installed".into(),
        InstallState::Failed { reason } => format!("failed: {reason}"),
        InstallState::Keeps { source } => format!("keeps its own copy from {source}"),
    }
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// One entry as the owner reads it.
pub(crate) fn text(entry: &FleetInstall) -> String {
    let mut out = format!(
        "{}\t{}\t{}\t{}\n",
        entry.id,
        entry.plugin,
        if entry.commit.is_empty() {
            "(no commit read)"
        } else {
            short(&entry.commit)
        },
        if entry.confirmed {
            "confirmed"
        } else {
            "waits for you"
        }
    );
    out.push_str(&format!("  From {}\n", entry.source));
    if !entry.asks.is_empty() {
        out.push_str("  It asks for:\n");
        for ask in &entry.asks {
            out.push_str(&format!("    {ask}\n"));
        }
    }
    for worker in &entry.workers {
        out.push_str(&format!("  {}: {}\n", worker.name, state(&worker.state)));
    }
    out
}

pub fn run(command: Command) -> Result<()> {
    let client = worker()?;
    match command {
        Command::List { json } => {
            let entries: Vec<FleetInstall> = client
                .request(&PluginInstalls {})?
                .entries
                .into_iter()
                .filter(shown)
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else if entries.is_empty() {
                println!("No fleet install waits for you or failed.");
            } else {
                for entry in &entries {
                    print!("{}", text(entry));
                }
            }
        }
        Command::Confirm {
            id,
            yes,
            wait,
            request,
        } => {
            // An agent: the owner confirms on a card in its chat showing what installs.
            let again = format!("vendetta plugin fleet confirm {id}");
            if let Some(confirmed) = vendetta_secrets::cli::run_as_agent(
                "plugin_install_confirm",
                serde_json::json!({"id": id}),
                wait,
                request.clone(),
                &again,
            )? {
                let confirmed: FleetInstall = serde_json::from_value(confirmed)?;
                println!(
                    "Confirmed {} at {} for every worker",
                    confirmed.plugin,
                    short(&confirmed.commit)
                );
                return Ok(());
            }
            let entry = client
                .request(&PluginInstalls {})?
                .entries
                .into_iter()
                .find(|entry| entry.id == id)
                .with_context(|| {
                    format!("No fleet install {id}: `vendetta plugin fleet list` shows them")
                })?;
            eprint!("{}", text(&entry));
            let names: Vec<&str> = entry.workers.iter().map(|w| w.name.as_str()).collect();
            let question = format!(
                "Install {} on {} and any worker that turns it on later?",
                entry.plugin,
                names.join(", ")
            );
            if !super::cli::confirm(&question, yes)? {
                bail!("Not confirmed");
            }
            let confirmed = client.request(&PluginInstallConfirm { id })?;
            println!(
                "Confirmed {} at {} for every worker",
                confirmed.plugin,
                short(&confirmed.commit)
            );
        }
        Command::Retry { id } => {
            let entry = client.request(&PluginInstallRetry { id })?;
            let names: Vec<&str> = entry
                .workers
                .iter()
                .filter(|worker| failed(worker))
                .map(|worker| worker.name.as_str())
                .collect();
            println!("Retrying {} on {}", entry.plugin, names.join(", "));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vendetta_protocol::rpc::coordinator::FleetInstallWorker;

    fn entry(confirmed: bool, states: &[InstallState]) -> FleetInstall {
        FleetInstall {
            id: 4,
            plugin: "notes".into(),
            source: "me/notes".into(),
            commit: "0123456789abcdef".into(),
            asks: vec!["Runs `./notes` as you".into()],
            confirmed,
            retry: 0,
            workers: states
                .iter()
                .enumerate()
                .map(|(at, state)| FleetInstallWorker {
                    id: at.to_string(),
                    name: ["arch", "mac"][at].into(),
                    state: state.clone(),
                })
                .collect(),
        }
    }

    #[test]
    fn the_list_shows_what_waits_or_failed_with_each_workers_state() {
        let failed = InstallState::Failed {
            reason: "no macOS build".into(),
        };
        let waiting = entry(false, &[InstallState::NeedsConfirm, failed.clone()]);
        assert!(shown(&waiting));
        assert!(shown(&entry(true, &[InstallState::Installed, failed])));
        assert!(!shown(&entry(
            true,
            &[InstallState::Installed, InstallState::Installing]
        )));
        assert_eq!(
            text(&waiting),
            "4\tnotes\t0123456789ab\twaits for you\n  From me/notes\n  It asks for:\n    \
             Runs `./notes` as you\n  arch: waits for you\n  mac: failed: no macOS build\n"
        );
    }
}
