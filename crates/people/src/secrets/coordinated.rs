//! The coordinator's `local://` for the owner at a joined worker: that worker
//! runs no `local-secrets`, so the owner's `secret save --vault MCP` goes over
//! the link to the coordinator's. An agent is never sent.

use anyhow::Result;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use vendetta_protocol::secrets::{Actor, ErrorCode, STATUS, service_for};
use vendetta_secrets::{Asker, coded};

pub(super) const SCHEME: &str = "local";
pub(super) const PLUGIN: &str = "local-secrets";

/// Whether `local://` is the coordinator's for this worker: it is linked and
/// runs no `local-secrets` of its own (one that is starting or restarting
/// keeps its owner's `local://` here).
pub(super) fn forwarded() -> bool {
    vendetta_base::link::linked()
        && !vendetta_plugins::is_enabled(PLUGIN)
        && !vendetta_plugins::services::declares(&service_for(SCHEME), STATUS)
}

/// Whether `asker` is the owner: anyone else sees the coordinator's `local://`
/// as holding nothing, and saves nowhere in it.
pub(super) fn owner(asker: &Asker) -> bool {
    asker.context.actor == Some(Actor::Owner)
}

/// `method` of the coordinator's `local-secrets`, for the owner alone.
pub(super) fn call<A: Serialize, R: DeserializeOwned>(
    method: &str,
    args: &A,
    asker: &Asker,
) -> Result<R> {
    if !owner(asker) {
        return Err(coded(
            ErrorCode::Unavailable,
            "the coordinator's local:// is the owner's, not an agent's",
        ));
    }
    // Headroom over the coordinator's own 20 s wait for its `local-secrets`.
    let answer = vendetta_base::link::ask_coordinator(
        "coordinator_local_secret",
        json!({"method": method, "args": serde_json::to_value(args)?}),
        std::time::Duration::from_secs(35),
    )
    .map_err(|error| {
        let text = format!("{error:#}");
        // The coordinator's own code and words stay; only a link that failed is unavailable.
        match ErrorCode::of(&text) {
            Some(_) => anyhow::anyhow!(text),
            None => coded(ErrorCode::Unavailable, &text),
        }
    })?;
    serde_json::from_value(answer).map_err(|_| {
        coded(
            ErrorCode::Failed,
            &format!("the coordinator answered {method} wrongly"),
        )
    })
}
