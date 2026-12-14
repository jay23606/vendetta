//! What the apps still read of their rows besides the server's list: a
//! project's search, its live and ended teams, and Simple mode's flat lists.
use crate::models::AgentState;
use std::collections::HashSet;

/// What these read of a chat.
#[derive(Clone, Debug)]
pub struct TreeTopic<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub state: AgentState,
    /// When it was last active, in milliseconds.
    pub activity: i64,
    /// A project file declares it: it always runs.
    pub declared: bool,
}

/// One row: a chat, by its index in the topics given, and how many managers
/// above it it is listed beneath. A chat with several shown managers has a
/// row beneath each; the row's manager is the nearest row above it one
/// level up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitTreeRow {
    pub topic: u32,
    pub depth: u32,
    /// On a top-level row of a member none of whose managers share its
    /// project: its oldest manager, by topic index, in any state. The row
    /// reads "Managed by" it, which opens the manager's chat.
    #[cfg_attr(feature = "ffi", uniffi(default = None))]
    pub managed_by: Option<u32>,
    /// On a nested row whose chat's project differs from its manager's: the
    /// row shows the member's project.
    #[cfg_attr(feature = "ffi", uniffi(default = false))]
    pub elsewhere: bool,
    /// Which of its siblings' groups it sorts in, when the app knows it.
    #[cfg_attr(feature = "ffi", uniffi(default = None))]
    pub band: Option<KitBand>,
}

/// The groups a project's agents, and each team's members, are listed in:
/// list-order's.
pub use vendetta_list_order::Band as KitBand;

impl KitTreeRow {
    /// The row's chat, as an index into the topics given.
    pub fn index(&self) -> usize {
        self.topic as usize
    }
}

/// The blocks of rows: each top-level chat with everyone listed beneath it.
pub fn blocks(rows: &[KitTreeRow]) -> Vec<&[KitTreeRow]> {
    let mut blocks = Vec::new();
    let mut start = 0;
    for (index, row) in rows.iter().enumerate().skip(1) {
        if row.depth <= rows[start].depth {
            blocks.push(&rows[start..index]);
            start = index;
        }
    }
    if !rows.is_empty() {
        blocks.push(&rows[start..]);
    }
    blocks
}

/// A block's direct members' blocks.
fn sub_blocks(block: &[KitTreeRow]) -> Vec<&[KitTreeRow]> {
    blocks(&block[1..])
}

/// Whether a title holds the query, ignoring case.
#[cfg_attr(feature = "ffi", uniffi::export(name = "tree_title_matches"))]
#[cfg_attr(feature = "wasm", wasm_bindgen::prelude::wasm_bindgen(js_name = treeTitleMatches))]
pub fn title_matches(title: &str, query: &str) -> bool {
    let query = query.trim_matches([' ', '\t']);
    query.is_empty() || title.to_lowercase().contains(&query.to_lowercase())
}

/// The rows whose names hold `query`, as a project's page searches them: a
/// manager that matches keeps its team, one that does not shows with those
/// of its members that do, at any depth.
pub fn matching(rows: &[KitTreeRow], topics: &[TreeTopic], query: &str) -> Vec<KitTreeRow> {
    if query.trim_matches([' ', '\t']).is_empty() {
        return rows.to_vec();
    }
    fn kept(block: &[KitTreeRow], topics: &[TreeTopic], query: &str, out: &mut Vec<KitTreeRow>) {
        if title_matches(topics[block[0].index()].title, query) {
            out.extend_from_slice(block);
            return;
        }
        let mut found = Vec::new();
        for member in sub_blocks(block) {
            kept(member, topics, query, &mut found);
        }
        if !found.is_empty() {
            out.push(block[0]);
            out.extend(found);
        }
    }
    let mut out = Vec::new();
    for block in blocks(rows) {
        kept(block, topics, query, &mut out);
    }
    out
}

/// A project page's teams split into those still live, with anyone running
/// or declared by a file, and those that ended: each block stays whole.
pub fn live_and_ended(
    rows: &[KitTreeRow],
    topics: &[TreeTopic],
    starting: &[&str],
) -> (Vec<KitTreeRow>, Vec<KitTreeRow>) {
    let (mut live, mut ended) = (Vec::new(), Vec::new());
    for block in blocks(rows) {
        let alive = block.iter().any(|row| {
            let topic = &topics[row.index()];
            topic.state != AgentState::Exited || topic.declared || starting.contains(&topic.id)
        });
        if alive { &mut live } else { &mut ended }.extend_from_slice(block);
    }
    (live, ended)
}

/// What Simple mode shows of a state: working, its team working, needing
/// the person, at its usage limit, or idle.
pub fn simple_state(state: AgentState) -> AgentState {
    match state {
        AgentState::Running | AgentState::Starting => AgentState::Running,
        AgentState::Question
        | AgentState::Approval
        | AgentState::TeamWorking
        | AgentState::Limited => state,
        _ => AgentState::Idle,
    }
}

/// Chats a project shows in Simple mode before "Show N more", besides those
/// working or needing the person.
pub const SIMPLE_LIMIT: usize = 6;

/// A section's chats in Simple mode: flat, each once, newest activity first.
pub fn simple_chats(rows: &[KitTreeRow], topics: &[TreeTopic]) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut chats: Vec<usize> = rows
        .iter()
        .map(KitTreeRow::index)
        .filter(|t| seen.insert(*t))
        .collect();
    chats.sort_by(|a, b| topics[*b].activity.cmp(&topics[*a].activity));
    chats
}

/// Which of Simple's chats show: every one working or needing the person,
/// then the newest others up to `limit`, until asked for more.
pub fn simple_shown(states: &[AgentState], expanded: bool, limit: usize) -> Vec<bool> {
    if expanded {
        return vec![true; states.len()];
    }
    let kept = states
        .iter()
        .filter(|s| simple_state(**s) != AgentState::Idle)
        .count();
    let mut room = limit.saturating_sub(kept);
    states
        .iter()
        .map(|state| {
            if simple_state(*state) != AgentState::Idle {
                return true;
            }
            let fits = room > 0;
            room = room.saturating_sub(1);
            fits
        })
        .collect()
}
