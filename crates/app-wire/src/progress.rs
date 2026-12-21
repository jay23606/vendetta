//! Agent plan/progress strip and card wire types.

use crate::*;
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

/// An agent's plan as the strip and the card show it: its Progress.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    /// New when a plan is created or replaced.
    pub id: String,
    /// Grows with each change of this plan.
    pub rev: Rev,
    pub summary: ProgressSummary,
    pub phases: Vec<ProgressPhase>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressSummary {
    pub done: u32,
    /// Every item but abandoned ones.
    pub total: u32,
    pub active: u32,
    pub pending: u32,
    pub blocked: u32,
    pub abandoned: u32,
    /// The first item in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<ProgressItem>,
    /// The first pending item after `now`, else the first pending one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<ProgressItem>,
    /// The last done item, in list order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_done: Option<ProgressItem>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressPhase {
    pub name: String,
    pub items: Vec<ProgressItem>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressItem {
    /// Stable within its plan while the item continues.
    pub id: String,
    pub text: String,
    pub status: PlanStatus,
    /// Who does it: the reference as `refs` lists one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Ref>,
    /// The change holding its work: `vendetta://page/diff/change-ID`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProgressChangeKind {
    Added,
    Removed,
    Pending,
    Started,
    Done,
    Blocked,
    Abandoned,
}

/// One change, as a short update shows it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressChange {
    pub kind: ProgressChangeKind,
    /// The item as it is now; as it was, for `removed`.
    pub item: ProgressItem,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressUpdate {
    /// The plan it changed.
    pub plan: String,
    /// In list order: status changes and additions, then removals.
    pub changes: Vec<ProgressChange>,
    /// After the change.
    pub done: u32,
    pub total: u32,
}

/// A chat's Progress: one per chat with a plan in the snapshot's `progress`,
/// and the `agent_progress` event.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentProgress {
    pub topic: String,
    /// Absent when the plan was cleared or its conversation changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}

/// On an owner message that replied to an item of the agent's Progress.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressItemRef {
    pub plan: String,
    pub item: String,
    /// The item's text when the owner replied.
    pub text: String,
}

/// The Progress item a `send` replies to: the plan's `id` and the item's.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressItemTarget {
    pub plan: String,
    pub item: String,
}
