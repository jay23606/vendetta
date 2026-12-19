//! An agent asks the owner to run an owner-only method (`secret_run`,
//! docs/protocol.md): a card in its chat shows the method and its exact
//! arguments, the method runs once, as the owner, only when they allow it,
//! and what it answers goes back to the agent. Approvals are never run this
//! way (`delegated::askable`).

use super::delegated::askable;
use super::methods::Control;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicBool;
use vendetta_protocol::rpc::coordinator::{FleetInstall, InstallState};
use vendetta_protocol::secrets::{AgentRef, RequestState, SecretRunAnswer, SecretRunArgs};
use vendetta_secrets::{Command, Secrets};

/// A card line's title and detail show whole: longer ones are refused.
const MAX_TITLE: usize = 100;
const MAX_DETAIL: usize = 200;

/// Whether `c` shows nothing or changes direction, so a card line could read
/// as something its text is not.
fn disguised(c: char) -> bool {
    c.is_control() || vendetta_kit::secret_card::hidden(c)
}

/// One card line, refused if the card would not show it whole.
fn line(title: &str, detail: &str) -> Result<(String, String)> {
    ensure!(
        title.chars().count() <= MAX_TITLE && detail.chars().count() <= MAX_DETAIL,
        "{title}: too long to show whole on a card (at most {MAX_DETAIL} characters); \
         the owner must run it themselves"
    );
    ensure!(
        !title.chars().chain(detail.chars()).any(disguised),
        "{title}: holds characters a card would not show; the owner must run it themselves"
    );
    Ok((title.to_owned(), detail.to_owned()))
}

/// What the card shows of `method` and `params`: one line for the method and
/// one for each argument, as compact JSON.
fn lines(method: &str, params: &Value) -> Result<Vec<(String, String)>> {
    let mut lines = vec![line("Method", method)?];
    if let Some(object) = params.as_object() {
        for (key, value) in object {
            lines.push(line(key, &value.to_string())?);
        }
    }
    Ok(lines)
}

/// What the owner reads of a fleet install the agent asks to confirm: the
/// plugin, its source and commit, what it asks for and the workers it
/// installs on.
fn fleet_lines(entry: &FleetInstall) -> Result<Vec<(String, String)>> {
    let mut lines = vec![
        line("Plugin", &entry.plugin)?,
        line("From", &entry.source)?,
        line("Commit", &entry.commit)?,
    ];
    for ask in &entry.asks {
        lines.push(line("It asks for", ask)?);
    }
    for worker in &entry.workers {
        let state = match &worker.state {
            InstallState::NeedsConfirm => "waits for you".to_owned(),
            InstallState::Installing => "installing".to_owned(),
            InstallState::Installed => "installed".to_owned(),
            InstallState::Failed { reason } => format!("failed: {reason}"),
            InstallState::Keeps { source } => format!("keeps its own copy from {source}"),
        };
        lines.push(line(&worker.name, &state)?);
    }
    Ok(lines)
}

/// The card for `method` with `params`, its hash covering every line it shows.
fn command(owner: &mut Control, method: &str, params: &Value) -> Result<Command> {
    let (title, changes) = if method == "plugin_install_confirm" {
        let id = params["id"]
            .as_u64()
            .filter(|_| params.as_object().is_some_and(|object| object.len() == 1));
        let Some(id) = id else {
            bail!("plugin_install_confirm takes {{id}}");
        };
        let installs: vendetta_protocol::rpc::coordinator::FleetInstalls =
            serde_json::from_value(owner.call("plugin_installs", json!({}))?)?;
        let Some(entry) = installs.entries.iter().find(|entry| entry.id == id) else {
            bail!("No fleet install {id}: `vendetta plugin fleet list` shows them");
        };
        (
            format!(
                "installing {} on every worker that turns it on",
                entry.plugin
            ),
            fleet_lines(entry)?,
        )
    } else {
        (format!("running {method}"), lines(method, params)?)
    };
    let mut hash = Sha256::new();
    hash.update(method.as_bytes());
    hash.update([0]);
    hash.update(params.to_string().as_bytes());
    for (title, detail) in &changes {
        hash.update([0]);
        hash.update(title.as_bytes());
        hash.update([0]);
        hash.update(detail.as_bytes());
    }
    Ok(Command {
        title,
        hash: hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        changes,
    })
}

/// `secret_run` for `agent`: the card, then the run once it is allowed.
pub(crate) fn serve(
    control: &mut Control,
    secrets: &Secrets,
    agent: &AgentRef,
    params: Value,
    stop: &AtomicBool,
) -> Result<Value> {
    let args: SecretRunArgs =
        serde_json::from_value(if params.is_null() { json!({}) } else { params })
            .map_err(|error| anyhow::anyhow!("Invalid arguments: {error}"))?;
    let method = args.method.trim();
    ensure!(
        askable(method),
        "owner_only: {method} is never run on an agent's ask: approvals and secrets stay yours \
         to decide at the prompt or its card"
    );
    ensure!(
        vendetta_protocol::schema::methods().contains(&method),
        "Unknown method {method}"
    );
    let arguments = match args.params {
        None | Some(Value::Null) => json!({}),
        Some(arguments) if arguments.is_object() => arguments,
        Some(_) => bail!("params is an object: the method's arguments"),
    };
    let mut owner = control.as_owner();
    let command = command(&mut owner, method, &arguments)?;
    let asked =
        secrets.command_request(agent, &command, args.wait_ms, args.request.as_deref(), stop)?;
    let answer = |state, result| SecretRunAnswer {
        state,
        request: asked.request.clone(),
        result,
    };
    let done = match asked.state {
        RequestState::Granted => {
            ensure!(
                asked
                    .request
                    .as_deref()
                    .is_some_and(|id| secrets.claim_command(id)),
                "secrets_expired: the owner's yes for {method} was used already; ask again"
            );
            let title = agent.title.as_deref().unwrap_or("an agent");
            eprintln!(
                "Owner: ran {method} for {title} ({}) as the owner allowed on its card",
                agent.conversation_key
            );
            vendetta_agents::agents::annotations::worker_note(
                &agent.conversation_key,
                &format!("Ran {method} as you allowed on its card"),
            );
            let result = owner.call(method, arguments)?;
            answer(RequestState::Granted, Some(result))
        }
        state => answer(state, None),
    };
    Ok(serde_json::to_value(done)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_and_secrets_are_never_asked() {
        for never in [
            "answer_agent_approval",
            "answer_agent_dialog",
            "answer_agent_question",
            "owner_agents_confirm",
            "credential_approve",
            "secret_decide",
            "secret_policy_confirm",
            "secret_run",
            "secret_confirm",
        ] {
            assert!(!askable(never), "{never}");
        }
        for method in [
            "plugin_install_confirm",
            "workflow_install",
            "trust_project",
        ] {
            assert!(askable(method), "{method}");
        }
        for method in vendetta_base::settings::owner::DELEGABLE {
            assert!(askable(method), "{method}");
        }
    }

    #[test]
    fn a_pending_fleet_install_shows_what_it_installs_and_asks_for() {
        use vendetta_protocol::rpc::coordinator::FleetInstallWorker;
        let mut entry = FleetInstall {
            id: 4,
            plugin: "notes".into(),
            source: "me/notes".into(),
            commit: "0123456789abcdef".into(),
            asks: vec!["Runs `./notes` as you".into()],
            confirmed: false,
            retry: 0,
            workers: vec![FleetInstallWorker {
                id: "a".into(),
                name: "arch".into(),
                state: InstallState::NeedsConfirm,
            }],
        };
        let shown = fleet_lines(&entry).unwrap();
        let titles: Vec<&str> = shown.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(titles, ["Plugin", "From", "Commit", "It asks for", "arch"]);
        assert_eq!(shown[4].1, "waits for you");
        // A commit that moved is another card.
        entry.commit = "fedcba9876543210".into();
        assert_ne!(shown, fleet_lines(&entry).unwrap());
    }

    #[test]
    fn a_card_shows_every_argument_whole_or_is_refused() {
        let shown = lines("trust_project", &json!({"folder": "/tmp/a", "n": 1})).unwrap();
        assert_eq!(
            shown,
            [
                ("Method".to_owned(), "trust_project".to_owned()),
                ("folder".to_owned(), "\"/tmp/a\"".to_owned()),
                ("n".to_owned(), "1".to_owned()),
            ]
        );
        assert!(lines("m", &json!({"a": "x".repeat(300)})).is_err());
        assert!(lines("m", &json!({"a": "gone\u{202e}fdp"})).is_err());
    }
}
