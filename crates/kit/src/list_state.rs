//! The chat list as the owner sorts it: by state (Needs you, Review,
//! Working, then Snoozed and Settled folded away) or by project (the
//! server's tree, each project's Needs you rows first). Decided once here;
//! the apps draw the sections as given and never sort. Both take the list
//! after `list_view::view`, so hidden chats are already gone.
use crate::models::AgentState;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use vendetta_app_wire::{ChatList, ListRow};

fn order_other() -> &'static str {
    vendetta_list_order::OTHER
}

/// What a section holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// By state: waiting on the owner's answer.
    NeedsYou,
    /// By state: ready, to be read.
    Review,
    /// By state: at work.
    Working,
    /// By state, and under By project's tree: hidden till a time.
    Snoozed,
    /// By state, and under By project's tree: done with.
    Settled,
    /// By project: a project's chats.
    Project,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::NeedsYou => "Needs you",
            Kind::Review => "Review",
            Kind::Working => "Working",
            Kind::Snoozed => "Snoozed",
            Kind::Settled => "Settled",
            Kind::Project => "",
        }
    }
}

/// What the sections read of a chat this device holds.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StateChat {
    pub topic: String,
    pub state: Option<AgentState>,
    /// Its final reply or another message waits unread.
    pub unread: bool,
    /// Since when a question or approval waits, else since its last activity.
    pub since_ms: Option<i64>,
    pub snoozed_until_ms: Option<i64>,
    pub settled: bool,
    /// Its project's group, which names its project in By state.
    pub group: Option<String>,
}

/// One row: the list's, and the project it belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    #[serde(flatten)]
    pub row: ListRow,
    /// Its project's group (a section's `id`); none in By project, where the
    /// section is the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Its project's name, which By state writes in faint text at the start of
    /// the row's second line; none in By project and for a chat in no project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Section {
    /// The project's ID (By project), else the kind's name.
    pub id: String,
    pub kind: Kind,
    /// "Needs you", or the project's name.
    pub title: String,
    /// Shown folded, with `count`, until opened: Snoozed and Settled.
    pub folded: bool,
    /// The chats it holds, each once, those beneath managers too.
    pub count: usize,
    /// By project: its most urgent state, what a collapsed project's header draws.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<AgentState>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StateList {
    /// The Master's chat, above every section.
    pub master: Option<String>,
    pub sections: Vec<Section>,
}

/// Where one chat sits by itself.
fn own(chat: &StateChat, now_ms: i64) -> Kind {
    if chat.settled {
        return Kind::Settled;
    }
    if chat.snoozed_until_ms.is_some_and(|until| until > now_ms) {
        return Kind::Snoozed;
    }
    match chat.state.unwrap_or_default() {
        AgentState::Question | AgentState::Approval | AgentState::Limited => Kind::NeedsYou,
        AgentState::Idle => Kind::Review,
        AgentState::Exited if chat.unread => Kind::Review,
        AgentState::Exited => Kind::Settled,
        AgentState::Running
        | AgentState::TeamWorking
        | AgentState::Starting
        | AgentState::Unknown => Kind::Working,
    }
}

/// A top-level row and every row beneath it.
struct Block {
    rows: Vec<usize>,
}

fn blocks(rows: &[ListRow]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        match out.last_mut() {
            Some(block) if row.depth > 0 => block.rows.push(at),
            _ => out.push(Block { rows: vec![at] }),
        }
    }
    out
}

/// A block's place: its most urgent chat's. A settled manager with a working
/// member shows under Working, with the team beneath.
fn block_kind(rows: &[ListRow], block: &Block, kinds: &HashMap<&str, Kind>) -> Option<Kind> {
    block
        .rows
        .iter()
        .filter_map(|&at| kinds.get(rows[at].topic.as_str()).copied())
        .min()
}

/// The longest wait among a block's chats that need the owner.
fn block_since(
    rows: &[ListRow],
    block: &Block,
    chats: &HashMap<&str, &StateChat>,
    kinds: &HashMap<&str, Kind>,
) -> i64 {
    block
        .rows
        .iter()
        .filter(|&&at| kinds.get(rows[at].topic.as_str()) == Some(&Kind::NeedsYou))
        .filter_map(|&at| chats.get(rows[at].topic.as_str())?.since_ms)
        .min()
        .unwrap_or(i64::MAX)
}

fn unread_block(
    rows: &[ListRow],
    block: &Block,
    chats: &HashMap<&str, &StateChat>,
    kinds: &HashMap<&str, Kind>,
) -> bool {
    block.rows.iter().any(|&at| {
        let topic = rows[at].topic.as_str();
        kinds.get(topic) == Some(&Kind::Review) && chats.get(topic).is_some_and(|c| c.unread)
    })
}

fn kinds(chats: &[StateChat], now_ms: i64) -> HashMap<&str, Kind> {
    chats
        .iter()
        .map(|c| (c.topic.as_str(), own(c, now_ms)))
        .collect()
}

/// The list by state: the Master, then Needs you (longest wait first), Review
/// (unread first), Working, and Snoozed and Settled folded. Each chat shows
/// once, a team with its manager; a team's manager is placed with its most
/// urgent member. Sections with no chat are left out.
pub fn by_state(list: &ChatList, chats: &[StateChat], now_ms: i64) -> StateList {
    let by_topic: HashMap<&str, &StateChat> = chats.iter().map(|c| (c.topic.as_str(), c)).collect();
    let kind = kinds(chats, now_ms);
    let titles: HashMap<&str, &String> = list
        .sections
        .iter()
        .map(|s| (s.id.as_str(), &s.title))
        .collect();
    // Each section's rows flattened in list order, a chat once: the first
    // top-level row of it wins, and a nested row of a chat shown earlier goes.
    let mut seen: HashSet<&str> = HashSet::new();
    // Each placed block: its wait, whether it holds unread, its place in the list, its rows.
    type Placed = (i64, bool, usize, Vec<Row>);
    let mut buckets: HashMap<Kind, Vec<Placed>> = HashMap::new();
    let mut order = 0usize;
    for section in &list.sections {
        let project = (!section.id.starts_with("project:")).then(|| section.id.clone());
        for block in blocks(&section.rows) {
            let head = section.rows[block.rows[0]].topic.as_str();
            if !by_topic.contains_key(head) || !seen.insert(head) {
                continue;
            }
            let rows: Vec<Row> = block
                .rows
                .iter()
                .enumerate()
                .filter(|&(at, &i)| {
                    at == 0
                        || (by_topic.contains_key(section.rows[i].topic.as_str())
                            && seen.insert(section.rows[i].topic.as_str()))
                })
                .map(|(_, &i)| {
                    let project = by_topic
                        .get(section.rows[i].topic.as_str())
                        .and_then(|c| c.group.clone())
                        .or_else(|| project.clone());
                    Row {
                        row: section.rows[i].clone(),
                        project_name: project
                            .as_ref()
                            .and_then(|id| titles.get(id.as_str()))
                            .filter(|t| !t.is_empty() && t.as_str() != order_other())
                            .map(|t| (*t).clone()),
                        project,
                    }
                })
                .collect();
            let Some(placed) = block_kind(&section.rows, &block, &kind) else {
                continue;
            };
            let since = block_since(&section.rows, &block, &by_topic, &kind);
            let unread = unread_block(&section.rows, &block, &by_topic, &kind);
            buckets
                .entry(placed)
                .or_default()
                .push((since, unread, order, rows));
            order += 1;
        }
    }
    let mut sections = Vec::new();
    for kind in [
        Kind::NeedsYou,
        Kind::Review,
        Kind::Working,
        Kind::Snoozed,
        Kind::Settled,
    ] {
        let Some(mut blocks) = buckets.remove(&kind) else {
            continue;
        };
        match kind {
            Kind::NeedsYou => blocks.sort_by_key(|(since, _, order, _)| (*since, *order)),
            Kind::Review => blocks.sort_by_key(|(_, unread, order, _)| (!*unread, *order)),
            _ => blocks.sort_by_key(|(_, _, order, _)| *order),
        }
        let rows: Vec<Row> = blocks
            .into_iter()
            .flat_map(|(_, _, _, rows)| rows)
            .collect();
        sections.push(Section {
            id: serde_json::to_value(kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            kind,
            title: kind.title().to_owned(),
            folded: matches!(kind, Kind::Snoozed | Kind::Settled),
            count: rows.len(),
            mark: None,
            rows,
        });
    }
    StateList {
        master: list.master.clone(),
        sections,
    }
}

/// The urgency order a collapsed project's mark follows.
fn urgency(state: AgentState) -> usize {
    crate::chat_row::COUNTED
        .iter()
        .position(|s| *s == state)
        .unwrap_or(usize::MAX)
}

/// The list by project: the server's tree as given (teams beneath managers,
/// Chats first, pinned projects), each project's Needs you blocks first, and
/// each section's most urgent state. Snoozed and settled chats leave the
/// tree: a block shows while any chat in it is awake; the rest follow as
/// folded Snoozed and Settled sections, flat.
pub fn by_project(list: &ChatList, chats: &[StateChat], now_ms: i64) -> StateList {
    let by_topic: HashMap<&str, &StateChat> = chats.iter().map(|c| (c.topic.as_str(), c)).collect();
    let kind = kinds(chats, now_ms);
    let mut sections = Vec::new();
    let mut away: HashMap<Kind, Vec<Row>> = HashMap::new();
    let mut away_seen: HashSet<&str> = HashSet::new();
    for section in &list.sections {
        let mut shown: Vec<(bool, usize, Vec<Row>)> = Vec::new();
        let mut mark: Option<AgentState> = None;
        let mut count = 0usize;
        for (order, block) in blocks(&section.rows).into_iter().enumerate() {
            let placed = block_kind(&section.rows, &block, &kind);
            let awake = matches!(placed, Some(Kind::NeedsYou | Kind::Review | Kind::Working));
            if !awake {
                // Held back, whole: its chats are listed once among Snoozed or Settled.
                for &at in &block.rows {
                    let row = &section.rows[at];
                    if let Some(k @ (Kind::Snoozed | Kind::Settled)) = kind.get(row.topic.as_str())
                        && away_seen.insert(row.topic.as_str())
                    {
                        away.entry(*k).or_default().push(Row {
                            row: ListRow {
                                depth: 0,
                                managed_by: None,
                                elsewhere: false,
                                ..row.clone()
                            },
                            project: Some(section.id.clone())
                                .filter(|id| !id.starts_with("project:")),
                            project_name: Some(section.title.clone()),
                        });
                    }
                }
                continue;
            }
            for &at in &block.rows {
                let topic = section.rows[at].topic.as_str();
                if let Some(chat) = by_topic.get(topic)
                    && matches!(
                        kind.get(topic),
                        Some(Kind::NeedsYou | Kind::Review | Kind::Working)
                    )
                {
                    count += 1;
                    let state = chat.state.unwrap_or_default();
                    if mark.is_none_or(|m| urgency(state) < urgency(m)) {
                        mark = Some(state);
                    }
                }
            }
            let needs = placed == Some(Kind::NeedsYou);
            let rows = block
                .rows
                .iter()
                .map(|&at| Row {
                    row: section.rows[at].clone(),
                    project: None,
                    project_name: None,
                })
                .collect();
            shown.push((!needs, order, rows));
        }
        shown.sort_by_key(|(rest, order, _)| (*rest, *order));
        sections.push(Section {
            id: section.id.clone(),
            kind: Kind::Project,
            title: section.title.clone(),
            folded: false,
            count,
            mark,
            rows: shown.into_iter().flat_map(|(_, _, rows)| rows).collect(),
        });
    }
    for k in [Kind::Snoozed, Kind::Settled] {
        if let Some(rows) = away.remove(&k) {
            sections.push(Section {
                id: serde_json::to_value(k)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                kind: k,
                title: k.title().to_owned(),
                folded: true,
                count: rows.len(),
                mark: None,
                rows,
            });
        }
    }
    StateList {
        master: list.master.clone(),
        sections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Case {
        name: String,
        view: String,
        now_ms: i64,
        list: ChatList,
        chats: Vec<StateChat>,
        /// Each section: `kind count [folded] [mark]`, its rows as `topic` indented two spaces a level.
        want: Vec<Want>,
        #[serde(default)]
        master: Option<String>,
    }

    #[derive(Deserialize)]
    struct Want {
        kind: Kind,
        #[serde(default)]
        id: Option<String>,
        count: usize,
        #[serde(default)]
        folded: bool,
        #[serde(default)]
        mark: Option<AgentState>,
        rows: Vec<String>,
    }

    #[test]
    fn sections_match_the_fixture() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../../fixtures/kit/list_state.json")).unwrap();
        for case in cases {
            let got = match case.view.as_str() {
                "state" => by_state(&case.list, &case.chats, case.now_ms),
                _ => by_project(&case.list, &case.chats, case.now_ms),
            };
            assert_eq!(got.master, case.master, "{}: master", case.name);
            assert_eq!(
                got.sections.iter().map(|s| s.kind).collect::<Vec<_>>(),
                case.want.iter().map(|w| w.kind).collect::<Vec<_>>(),
                "{}: sections",
                case.name
            );
            for (section, want) in got.sections.iter().zip(&case.want) {
                let name = &case.name;
                assert_eq!(section.kind, want.kind, "{name}: kind");
                if let Some(id) = &want.id {
                    assert_eq!(&section.id, id, "{name}: id");
                }
                assert_eq!(section.count, want.count, "{name}: {:?} count", want.kind);
                assert_eq!(
                    section.folded, want.folded,
                    "{name}: {:?} folded",
                    want.kind
                );
                assert_eq!(section.mark, want.mark, "{name}: {:?} mark", want.kind);
                let rows: Vec<String> = section
                    .rows
                    .iter()
                    .map(|r| format!("{}{}", "  ".repeat(r.row.depth as usize), r.row.topic))
                    .collect();
                assert_eq!(rows, want.rows, "{name}: {:?} rows", want.kind);
            }
        }
    }
}
