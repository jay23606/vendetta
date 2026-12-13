//! The chat list as both apps show it, as the iOS kit built it: chats by
//! project, each team beneath its managers wherever its members run, a member
//! none of whose managers share its project also at the top of its own, a
//! project's page with its teams together, pinned projects first,
//! a project's search, and Simple mode's flat lists.
pub use crate::constants::CHATS;
use crate::models::AgentState;
use std::collections::{HashMap, HashSet};

/// What the list reads of a chat.
#[derive(Clone, Debug)]
pub struct TreeTopic<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub state: AgentState,
    pub group: Option<&'a str>,
    pub master: bool,
    /// The chats of its managers, oldest first.
    pub managers: Vec<&'a str>,
    /// When it was last active, in milliseconds.
    pub activity: i64,
    /// When the chat was created, in milliseconds (immutable default sort key).
    pub created_ms: i64,
    /// A project file declares it: it always runs.
    pub declared: bool,
    /// A new agent's chat still starting (`Topic::start`), failed ones too:
    /// listed whatever its state, so its Retry stays reachable.
    pub start: bool,
    /// It holds unread messages the app badge counts: an exited agent's chat
    /// stays listed until they are read, so a finished task's reply waits there.
    pub unread: bool,
    /// Where it runs (`place::full`), which the list's filter matches too;
    /// empty when unnamed.
    pub place: &'a str,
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
    /// Which of its siblings' groups it sorts in; rows the tree builds always
    /// carry one, rows an app makes may not.
    #[cfg_attr(feature = "ffi", uniffi(default = None))]
    pub band: Option<KitBand>,
}

/// The groups a project's agents, and each team's members, are listed in,
/// top to bottom (docs/protocol.md, List order). A row is in the first that
/// matches; a manual reorder moves it only among its group's siblings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum KitBand {
    /// In the owner's pins.
    Pinned,
    /// A project file declares it.
    Declared,
    /// Any other not exited, or one this device is resuming.
    #[default]
    Live,
    Exited,
}

impl KitBand {
    /// Its name on the web: `pinned`, `declared`, `live`, `exited`.
    pub fn name(self) -> &'static str {
        match self {
            KitBand::Pinned => "pinned",
            KitBand::Declared => "declared",
            KitBand::Live => "live",
            KitBand::Exited => "exited",
        }
    }

    /// Reads `name`'s names; anything else is none.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "pinned" => KitBand::Pinned,
            "declared" => KitBand::Declared,
            "live" => KitBand::Live,
            "exited" => KitBand::Exited,
            _ => return None,
        })
    }
}

impl KitTreeRow {
    /// The row's chat, as an index into the topics given.
    pub fn index(&self) -> usize {
        self.topic as usize
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitTreeSection {
    /// The group's ID, or `ungrouped`.
    pub id: String,
    pub title: String,
    /// Each chat in order, a manager followed by its team at any depth.
    pub rows: Vec<KitTreeRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitTree {
    /// The most recently active Master chat shown, by topic index.
    pub master: Option<u32>,
    pub sections: Vec<KitTreeSection>,
}

/// How many levels of teams a list nests; deeper members show at the last.
pub const DEEPEST: u32 = 8;

/// What the list asks of a tree.
pub struct Query<'a> {
    /// Chats whose title or project holds it, ignoring case.
    pub filter: &'a str,
    /// Without, chats of exited agents are left out, but for those with unread
    /// messages (`TreeTopic::unread`), and projects with only those left out.
    pub exited: bool,
    /// Chats the server still lists as exited that this device is resuming.
    pub starting: &'a [&'a str],
    /// One project's chats and their teams, wherever those run.
    pub project: Option<&'a str>,
    /// The owner's manual agent order, as topic IDs. Unordered agents appear
    /// at the top by `created_ms` descending; ordered agents follow in order.
    pub order: &'a [&'a str],
    /// The owner's pinned agents, as topic IDs: the first group of their
    /// project's rows, or their team's.
    pub pinned: &'a [&'a str],
}

/// Each shown chat's shown managers, oldest first. A link on a loop, a chat
/// its own manager at any depth, which the worker never makes, is left out.
fn managers(
    topics: &[TreeTopic],
    shown: &HashSet<usize>,
    by_id: &HashMap<&str, usize>,
) -> HashMap<usize, Vec<usize>> {
    let mut managers: HashMap<usize, Vec<usize>> = HashMap::new();
    for &index in shown {
        let topic = &topics[index];
        let mut list: Vec<usize> = Vec::new();
        for above in &topic.managers {
            if let Some(&manager) = by_id.get(above).filter(|m| shown.contains(m))
                && !list.contains(&manager)
            {
                list.push(manager);
            }
        }
        if !list.is_empty() {
            managers.insert(index, list);
        }
    }
    let looping: Vec<(usize, usize)> = managers
        .iter()
        .flat_map(|(&member, list)| list.iter().map(move |&manager| (member, manager)))
        .filter(|&(member, manager)| above_any(&managers, manager, member))
        .collect();
    for (member, manager) in looping {
        if let Some(list) = managers.get_mut(&member) {
            list.retain(|&m| m != manager);
            if list.is_empty() {
                managers.remove(&member);
            }
        }
    }
    managers
}

/// Whether `target` is `start` or a manager above it at any depth.
fn above_any(managers: &HashMap<usize, Vec<usize>>, start: usize, target: usize) -> bool {
    let mut seen = HashSet::new();
    let mut stack = vec![start];
    while let Some(current) = stack.pop() {
        if current == target {
            return true;
        }
        if seen.insert(current) {
            stack.extend(managers.get(&current).into_iter().flatten().copied());
        }
    }
    false
}

/// The chats by project, as the list shows them; `groups` are each group's ID and title.
pub fn tree(topics: &[TreeTopic], groups: &[(&str, &str)], query: &Query) -> KitTree {
    let needle = query.filter.trim_matches([' ', '\t']).to_lowercase();
    let state = |index: usize| {
        let topic = &topics[index];
        if topic.state == AgentState::Exited && query.starting.contains(&topic.id) {
            AgentState::Starting
        } else {
            topic.state
        }
    };
    let group_title = |group: Option<&str>| {
        group.and_then(|id| {
            groups
                .iter()
                .find(|(g, _)| *g == id)
                .map(|(_, title)| *title)
        })
    };
    let visible: Vec<usize> = (0..topics.len())
        .filter(|&i| {
            let topic = &topics[i];
            (query.exited
                || state(i) != AgentState::Exited
                || topic.master
                || topic.start
                || topic.unread)
                && (needle.is_empty()
                    || topic.title.to_lowercase().contains(&needle)
                    || topic.place.to_lowercase().contains(&needle)
                    || group_title(topic.group).is_some_and(|t| t.to_lowercase().contains(&needle)))
        })
        .collect();
    let master =
        visible
            .iter()
            .copied()
            .filter(|&i| topics[i].master)
            .fold(None::<usize>, |best, i| match best {
                Some(b) if topics[b].activity >= topics[i].activity => Some(b),
                _ => Some(i),
            });
    let by_id: HashMap<&str, usize> = topics.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    // A member none of whose managers, shown or not, share its project: its
    // oldest manager. The Master manages no team: a link to it counts for nothing.
    let away = |index: usize| -> Option<usize> {
        let topic = &topics[index];
        let mut present = topic
            .managers
            .iter()
            .filter_map(|m| by_id.get(m).copied())
            .filter(|&m| m != index && !topics[m].master)
            .peekable();
        present.peek()?;
        let mut first = None;
        for manager in present {
            if topics[manager].group == topic.group {
                return None;
            }
            first = first.or(Some(manager));
        }
        first
    };
    let mut shown: HashSet<usize> = visible
        .iter()
        .copied()
        .filter(|&i| !topics[i].master)
        .collect();
    let mut manager_of = managers(topics, &shown, &by_id);
    if let Some(project) = query.project {
        // The project's chats, and beneath them their teams at any depth.
        let all = shown.clone();
        shown = all
            .iter()
            .copied()
            .filter(|&i| group_title(topics[i].group).unwrap_or("Other") == project)
            .collect();
        loop {
            let added: Vec<usize> = all
                .iter()
                .copied()
                .filter(|i| {
                    !shown.contains(i)
                        && manager_of
                            .get(i)
                            .is_some_and(|ms| ms.iter().any(|m| shown.contains(m)))
                })
                .collect();
            if added.is_empty() {
                break;
            }
            shown.extend(added);
        }
        manager_of = managers(topics, &shown, &by_id);
    }
    let rank_map: HashMap<&str, usize> = query
        .order
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();
    let rank = |id: &str| rank_map.get(id).copied();
    let band = |index: usize| {
        let topic = &topics[index];
        if query.pinned.contains(&topic.id) {
            KitBand::Pinned
        } else if topic.declared {
            KitBand::Declared
        } else if state(index) != AgentState::Exited {
            KitBand::Live
        } else {
            KitBand::Exited
        }
    };
    let bands: HashMap<usize, KitBand> = shown.iter().map(|&i| (i, band(i))).collect();
    // Group first, then the manual order: unordered agents newest first, then
    // the ordered ones in it. Nothing that changes as agents work moves a row.
    let order = |a: &usize, b: &usize| {
        bands[a]
            .cmp(&bands[b])
            .then_with(|| match (rank(topics[*a].id), rank(topics[*b].id)) {
                (Some(ra), Some(rb)) => ra.cmp(&rb),
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (None, None) => topics[*b]
                    .created_ms
                    .cmp(&topics[*a].created_ms)
                    .then_with(|| topics[*a].id.cmp(topics[*b].id)),
            })
    };
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for &index in &shown {
        for &manager in manager_of.get(&index).into_iter().flatten() {
            members.entry(manager).or_default().push(index);
        }
    }
    fn everyone(members: &HashMap<usize, Vec<usize>>, id: usize, out: &mut Vec<usize>) {
        for &member in members.get(&id).into_iter().flatten() {
            if !out.contains(&member) {
                out.push(member);
                everyone(members, member, out);
            }
        }
    }
    // Beneath the deepest level, the rest of a team shows at that level.
    // A row at the deepest level is marked against its listed manager's
    // project; past it, against the head of the team it shows beneath.
    fn beneath(
        topics: &[TreeTopic],
        members: &HashMap<usize, Vec<usize>>,
        bands: &HashMap<usize, KitBand>,
        order: &dyn Fn(&usize, &usize) -> std::cmp::Ordering,
        topic: usize,
        depth: u32,
        rows: &mut Vec<KitTreeRow>,
    ) {
        let row = |member: usize| KitTreeRow {
            topic: member as u32,
            depth,
            managed_by: None,
            elsewhere: topics[member].group != topics[topic].group,
            band: bands.get(&member).copied(),
        };
        if depth >= DEEPEST {
            let mut all = Vec::new();
            everyone(members, topic, &mut all);
            all.sort_by(order);
            rows.extend(all.into_iter().map(row));
            return;
        }
        let mut team = members.get(&topic).cloned().unwrap_or_default();
        team.sort_by(order);
        for member in team {
            rows.push(row(member));
            beneath(topics, members, bands, order, member, depth + 1, rows);
        }
    }
    let mut by_group: Vec<(&str, Vec<usize>)> = Vec::new();
    for &index in &shown {
        // Also at the top of its own project, where that project shows.
        let own = away(index).is_some()
            && query
                .project
                .is_none_or(|p| group_title(topics[index].group).unwrap_or("Other") == p);
        if manager_of.contains_key(&index) && !own {
            continue;
        }
        let group = topics[index].group.unwrap_or("");
        match by_group.iter_mut().find(|(g, _)| *g == group) {
            Some((_, heads)) => heads.push(index),
            None => by_group.push((group, vec![index])),
        }
    }
    let mut sections: Vec<(i64, Option<usize>, KitTreeSection)> = by_group
        .into_iter()
        .map(|(group, mut heads)| {
            heads.sort_by(order);
            let mut rows = Vec::new();
            for head in heads {
                rows.push(KitTreeRow {
                    topic: head as u32,
                    depth: 0,
                    managed_by: away(head).map(|m| m as u32),
                    elsewhere: false,
                    band: bands.get(&head).copied(),
                });
                beneath(topics, &members, &bands, &order, head, 1, &mut rows);
            }
            // Stable section order: never jumps on activity while agents run.
            // Most recently created agent on top by default, honoring manual order on ties.
            let newest = rows
                .iter()
                .map(|r| topics[r.index()].created_ms)
                .max()
                .unwrap_or(0);
            let best_rank = rows.iter().filter_map(|r| rank(topics[r.index()].id)).min();
            let section = KitTreeSection {
                id: if group.is_empty() {
                    "ungrouped".to_owned()
                } else {
                    group.to_owned()
                },
                title: group_title(Some(group).filter(|g| !g.is_empty()))
                    .unwrap_or("Other")
                    .to_owned(),
                rows,
            };
            (newest, best_rank, section)
        })
        .collect();
    // Chats first, right below the Master; then newest created, then manual order, then title.
    sections.sort_by(|(na, ra, a), (nb, rb, b)| {
        (b.title == CHATS)
            .cmp(&(a.title == CHATS))
            .then_with(|| nb.cmp(na))
            .then_with(|| match (ra, rb) {
                (Some(ra), Some(rb)) => ra.cmp(rb),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| a.title.cmp(&b.title))
    });
    KitTree {
        master: master.map(|m| m as u32),
        sections: sections
            .into_iter()
            .map(|(_, _, section)| section)
            .collect(),
    }
}

/// Which chats Mark as Read covers, by index, each once: each of `chats` with
/// its team's chats at any depth, wherever they run, and each of `projects`
/// as entering it shows it, its exited and muted chats and its teams
/// included. A member under several managers counts once; the Master only
/// when named itself.
pub fn read_covers(
    topics: &[TreeTopic],
    groups: &[(&str, &str)],
    chats: &[&str],
    projects: &[&str],
) -> Vec<usize> {
    let by_id: HashMap<&str, usize> = topics.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for (index, topic) in topics.iter().enumerate() {
        for manager in &topic.managers {
            if let Some(&m) = by_id.get(manager)
                && m != index
            {
                members.entry(m).or_default().push(index);
            }
        }
    }
    let mut covered: Vec<usize> = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();
    for chat in chats {
        let Some(&start) = by_id.get(chat) else {
            continue;
        };
        let mut stack = vec![start];
        while let Some(index) = stack.pop() {
            if !seen.insert(index) {
                continue;
            }
            covered.push(index);
            let mut team = members.get(&index).cloned().unwrap_or_default();
            team.reverse();
            stack.extend(team);
        }
    }
    for project in projects {
        let shown = tree(
            topics,
            groups,
            &Query {
                filter: "",
                exited: true,
                starting: &[],
                project: Some(project),
                order: &[],
                pinned: &[],
            },
        );
        for row in shown.sections.iter().flat_map(|s| &s.rows) {
            if seen.insert(row.index()) {
                covered.push(row.index());
            }
        }
    }
    covered
}

/// What Mark all as read covers, by index, each once: every chat there is,
/// in the order home lists them with exited chats shown, the Master first and
/// any chat home would not place last.
pub fn read_all(topics: &[TreeTopic], groups: &[(&str, &str)]) -> Vec<usize> {
    let shown = tree(
        topics,
        groups,
        &Query {
            filter: "",
            exited: true,
            starting: &[],
            project: None,
            order: &[],
            pinned: &[],
        },
    );
    let mut covered: Vec<usize> = Vec::with_capacity(topics.len());
    let mut seen: HashSet<usize> = HashSet::new();
    let rows = shown
        .sections
        .iter()
        .flat_map(|s| &s.rows)
        .map(KitTreeRow::index);
    let master = shown.master.map(|m| m as usize);
    for index in master.into_iter().chain(rows).chain(0..topics.len()) {
        if seen.insert(index) {
            covered.push(index);
        }
    }
    covered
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

/// The rows a manual reorder may move the row at `at` among, by position in
/// `rows`, itself included, in order: the rows of its depth beneath the same
/// manager row (or the section's top rows) in its group. Rows without a group
/// count as one with each other. Empty when `at` is past the end.
pub fn siblings(rows: &[KitTreeRow], at: usize) -> Vec<usize> {
    let Some(row) = rows.get(at) else {
        return Vec::new();
    };
    let start = rows[..at]
        .iter()
        .rposition(|r| r.depth < row.depth)
        .map_or(0, |parent| parent + 1);
    rows[start..]
        .iter()
        .enumerate()
        .take_while(|(_, r)| r.depth >= row.depth)
        .filter(|(_, r)| r.depth == row.depth && r.band == row.band)
        .map(|(i, _)| start + i)
        .collect()
}

/// A block's direct members' blocks.
fn sub_blocks(block: &[KitTreeRow]) -> Vec<&[KitTreeRow]> {
    blocks(&block[1..])
}

/// Chats first, then pinned projects in pin order, then the rest in their own
/// order; each section's rows as they are.
pub fn arrange(tree: &KitTree, projects: &[&str]) -> KitTree {
    let rank = |id: &str, order: &[&str]| order.iter().position(|p| *p == id);
    let mut sections = tree.sections.clone();
    let mut top: Vec<KitTreeSection> = Vec::new();
    sections.retain(|s| {
        if s.title != CHATS && rank(&s.title, projects).is_some() {
            top.push(s.clone());
            false
        } else {
            true
        }
    });
    top.sort_by_key(|s| rank(&s.title, projects));
    let chats = sections.iter().position(|s| s.title == CHATS);
    if let Some(chats) = chats {
        top.insert(0, sections.remove(chats));
    }
    top.extend(sections);
    KitTree {
        master: tree.master,
        sections: top,
    }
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
