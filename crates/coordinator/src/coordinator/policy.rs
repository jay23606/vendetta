//! Which calls a worker may make on its link, and which of them a contained
//! worker may: one on a host another worker made (docs/dev/hosts.md). A
//! contained worker reaches no other worker, but to tell a manager of its own
//! agents what they did, and changes nothing they share.
//! [`CALLS`] names every call, and [`admit`] is asked before any is served,
//! so one that is not named is served to nobody.

use super::serve::Coordinator;
use anyhow::{Context, Result, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// Every worker: what it answers a contained one is its own alone.
    Every,
    /// The owner's own workers.
    Owners,
}

pub const CALLS: &[(&str, For)] = &[
    ("coordinator_app", For::Every),
    // Answered the holder: a contained worker is granted none.
    ("lease_acquire", For::Every),
    // Its own conversations, wrapped as its.
    ("fleet_chats_deleted", For::Every),
    // A team update to a manager of its own agents (`Router::team_update`).
    ("fleet_call", For::Every),
    // Answered that no other worker is there, as to a worker alone.
    ("fleet_list", For::Every),
    // Itself alone.
    ("list_workers", For::Every),
    // Its places alone (`projects.rs`).
    ("projects_sync", For::Every),
    // A run of a schedule that targets it.
    ("schedules_claim", For::Every),
    // Its own agents alone (`Shared::beyond`).
    ("shared_merge", For::Every),
    ("shared_set", For::Every),
    ("coordinator_invite_for", For::Owners),
    ("coordinator_local_secret", For::Owners),
    ("coordinator_provisioned", For::Owners),
    ("coordinator_remove_provisioned", For::Owners),
    ("credential_forget", For::Owners),
    ("credential_get", For::Owners),
    ("credential_list", For::Owners),
    ("credential_put", For::Owners),
    ("credential_recipients", For::Owners),
    ("fleet_create", For::Owners),
    ("fleet_final", For::Owners),
    ("fleet_host", For::Owners),
    ("fleet_master", For::Owners),
    ("fleet_schedule", For::Owners),
    ("lease_fence", For::Owners),
    ("lease_release", For::Owners),
    ("lease_renew", For::Owners),
    ("plugin_install_confirm", For::Owners),
    ("plugin_install_retry", For::Owners),
    ("plugin_installs", For::Owners),
    ("projects_bindings", For::Owners),
    ("projects_set", For::Owners),
    ("projects_trust", For::Owners),
    ("projects_workflows", For::Owners),
    ("schedules_commit", For::Owners),
    ("worker_set_icon", For::Owners),
];

/// Refuses worker `id`'s call of `method` unless [`CALLS`] gives it that; and
/// whether the worker is contained. One no longer enrolled makes none: what it
/// left behind was dropped.
pub(super) fn admit(coordinator: &Coordinator, id: &str, method: &str) -> Result<bool> {
    let (_, whose) = CALLS
        .iter()
        .find(|(name, _)| *name == method)
        .with_context(|| format!("Unknown method {method} on the coordinator's link"))?;
    let contained = !coordinator.registry.is_owner_worker(id);
    ensure!(
        !contained || coordinator.registry.provisioned(id),
        "Worker {id} is not enrolled"
    );
    ensure!(
        !contained || *whose == For::Every,
        "{}: worker {id} runs on a host another worker made, and {method} is only for the owner's own workers",
        vendetta_protocol::rpc::hosts::PROVISIONED_HOST
    );
    Ok(contained)
}
