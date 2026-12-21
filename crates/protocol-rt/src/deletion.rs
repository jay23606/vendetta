//! Runtime deletion-plan helpers backed by `/proc` process start times.

use crate::process::process_start;
use anyhow::Result;
use vendetta_protocol::{
    TopicRef,
    agent::Agent,
    deletion::{Deletion, Kind, Place, SelectionScope},
    history::Entry,
    pane::{Pane, TerminalRef},
};

/// Collects sorted unique scope members using [`process_start`].
pub fn scope_members(
    scopes: &[SelectionScope],
    panes: &[Pane<Agent>],
) -> Vec<(String, String, String, String, u32, String)> {
    Deletion::scope_members_with(scopes, panes, process_start)
}

/// Validates that selected scoped members still match using [`process_start`].
pub fn validate_members(deletion: &Deletion, panes: &[Pane<Agent>]) -> Result<()> {
    deletion.validate_members_with(panes, process_start)
}

/// Collects sorted unique pane keys using [`process_start`].
pub fn pane_keys(
    targets: &[(Kind, TerminalRef)],
    panes: &[Pane<Agent>],
) -> Vec<(String, String, u32, String)> {
    Deletion::pane_keys_with(targets, panes, process_start)
}

/// Builds a [`Deletion`] plan using [`process_start`].
pub fn new(
    server: &str,
    targets: Vec<(Kind, TerminalRef)>,
    panes: &[Pane<Agent>],
    entries: Vec<(Entry, Vec<(TopicRef, Place)>)>,
) -> Deletion {
    Deletion::new_with(server, targets, panes, entries, process_start)
}
