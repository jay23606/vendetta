//! The chat list's order (docs/protocol.md, List order), which the worker and
//! the app plugin compute and every client shows as given, and the views
//! clients derive from it without reordering (docs/app-protocol.md, Chat
//! list): hiding exited chats, search, and what Mark as read covers.
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

mod view;

pub use view::{Place, Shown, covers, covers_all, holds, matching, moved, shown, siblings};

/// The Chats project's name: always the first section.
pub const CHATS: &str = "Chats";

/// How many levels of teams the list nests; deeper members show at the last.
pub const DEEPEST: u32 = 8;

/// The section of chats in no group.
pub const UNGROUPED: &str = "ungrouped";

/// Its title.
pub const OTHER: &str = "Other";

/// The groups a project's agents, and each team's members, are listed in, top
/// to bottom; a chat is in the first that matches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Band {
    /// In the owner's pins.
    Pinned,
    /// A project file declares it.
    Declared,
    /// Any other not exited.
    #[default]
    Live,
    Exited,
}

impl Band {
    /// Its name on the wire: `pinned`, `declared`, `live`, `exited`.
    pub fn name(self) -> &'static str {
        match self {
            Band::Pinned => "pinned",
            Band::Declared => "declared",
            Band::Live => "live",
            Band::Exited => "exited",
        }
    }

    /// Reads [`Band::name`]'s names; anything else is none.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "pinned" => Band::Pinned,
            "declared" => Band::Declared,
            "live" => Band::Live,
            "exited" => Band::Exited,
            _ => return None,
        })
    }
}

/// What the order reads of a chat.
#[derive(Clone, Debug, Default)]
pub struct Chat<'a> {
    pub id: &'a str,
    /// Its project's group ID; none for chats in no group.
    pub group: Option<&'a str>,
    pub master: bool,
    /// Its managers' IDs, oldest first.
    pub managers: Vec<&'a str>,
    /// When its conversation was created, in milliseconds.
    pub created_ms: i64,
    /// A project file declares it.
    pub declared: bool,
    pub exited: bool,
}

/// What else the order reads.
#[derive(Clone, Debug, Default)]
pub struct Inputs<'a> {
    /// Each group's ID and title.
    pub groups: &'a [(&'a str, &'a str)],
    /// The owner's manual order, by chat ID.
    pub order: &'a [&'a str],
    /// The owner's pinned agents, by chat ID.
    pub pinned: &'a [&'a str],
    /// The owner's pinned projects, by title, in pin order.
    pub projects: &'a [&'a str],
    /// Projects to list though they have no chats, each `(id, title)`, in the
    /// order they follow the projects with chats; one whose ID a section
    /// already has is left out. A pinned one takes its pin's place.
    pub empty: &'a [(&'a str, &'a str)],
    /// The ID of the Chats section, which goes first, with chats or without.
    pub chats: &'a str,
}

/// One row: a chat by its index in the chats given, and where it sits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub chat: usize,
    /// How many managers above it it is listed beneath; its manager is the
    /// nearest row above it one level up.
    pub depth: u32,
    pub band: Band,
    /// On a top-level row of a member none of whose managers share its
    /// project: its oldest manager.
    pub managed_by: Option<usize>,
    /// On a nested row whose chat's project differs from its manager's.
    pub elsewhere: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Section {
    /// The group's ID, [`UNGROUPED`], or as [`Inputs::empty`] named it.
    pub id: String,
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    /// The Master's chat: of the Master's chats, one not exited first, then
    /// the newest created.
    pub master: Option<usize>,
    pub sections: Vec<Section>,
}

/// Each chat's managers among `chats`, oldest first, the Master left out. A
/// link on a loop, a chat its own manager at any depth, is left out.
fn managers(chats: &[Chat], by_id: &HashMap<&str, usize>) -> HashMap<usize, Vec<usize>> {
    let mut managers: HashMap<usize, Vec<usize>> = HashMap::new();
    for (index, chat) in chats.iter().enumerate() {
        if chat.master {
            continue;
        }
        let mut list: Vec<usize> = Vec::new();
        for above in &chat.managers {
            if let Some(&manager) = by_id.get(above)
                && !chats[manager].master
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

/// The list: every chat, the Master above every section, then each project's
/// chats with teams nested beneath their managers.
pub fn list(chats: &[Chat], inputs: &Inputs) -> List {
    let title_of = |group: Option<&str>| {
        group.and_then(|id| {
            inputs
                .groups
                .iter()
                .find(|(g, _)| *g == id)
                .map(|(_, title)| *title)
        })
    };
    let master = (0..chats.len())
        .filter(|&i| chats[i].master)
        .min_by(|&a, &b| {
            let (a, b) = (&chats[a], &chats[b]);
            a.exited
                .cmp(&b.exited)
                .then_with(|| b.created_ms.cmp(&a.created_ms))
                .then_with(|| a.id.cmp(b.id))
        });
    let by_id: HashMap<&str, usize> = chats.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    // A member none of whose managers share its project: its oldest manager.
    // The Master manages no team: a link to it counts for nothing.
    let away = |index: usize| -> Option<usize> {
        let chat = &chats[index];
        let mut first = None;
        for manager in chat
            .managers
            .iter()
            .filter_map(|m| by_id.get(m).copied())
            .filter(|&m| m != index && !chats[m].master)
        {
            if chats[manager].group == chat.group {
                return None;
            }
            first = first.or(Some(manager));
        }
        first
    };
    let manager_of = managers(chats, &by_id);
    let rank_map: HashMap<&str, usize> = inputs
        .order
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();
    let rank = |id: &str| rank_map.get(id).copied();
    let bands: Vec<Band> = chats
        .iter()
        .map(|chat| {
            if inputs.pinned.contains(&chat.id) {
                Band::Pinned
            } else if chat.declared {
                Band::Declared
            } else if !chat.exited {
                Band::Live
            } else {
                Band::Exited
            }
        })
        .collect();
    // Group first, then the manual order: unordered agents newest first, then
    // the ordered ones in it. Nothing that changes as agents work moves a row.
    let order = |a: &usize, b: &usize| {
        bands[*a]
            .cmp(&bands[*b])
            .then_with(|| match (rank(chats[*a].id), rank(chats[*b].id)) {
                (Some(ra), Some(rb)) => ra.cmp(&rb),
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (None, None) => chats[*b]
                    .created_ms
                    .cmp(&chats[*a].created_ms)
                    .then_with(|| chats[*a].id.cmp(chats[*b].id)),
            })
    };
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in 0..chats.len() {
        for &manager in manager_of.get(&index).into_iter().flatten() {
            members.entry(manager).or_default().push(index);
        }
    }
    let mut by_group: Vec<(&str, Vec<usize>)> = Vec::new();
    for index in (0..chats.len()).filter(|&i| !chats[i].master) {
        // Also at the top of its own project.
        if manager_of.contains_key(&index) && away(index).is_none() {
            continue;
        }
        let group = chats[index].group.unwrap_or("");
        match by_group.iter_mut().find(|(g, _)| *g == group) {
            Some((_, heads)) => heads.push(index),
            None => by_group.push((group, vec![index])),
        }
    }
    let beneath = Beneath {
        chats,
        members: &members,
        bands: &bands,
        order: &order,
    };
    let mut sections: Vec<(i64, Option<usize>, Section)> = by_group
        .into_iter()
        .map(|(group, mut heads)| {
            heads.sort_by(order);
            let mut rows = Vec::new();
            for head in heads {
                rows.push(Row {
                    chat: head,
                    depth: 0,
                    band: bands[head],
                    managed_by: away(head),
                    elsewhere: false,
                });
                beneath.rows(head, 1, &mut rows);
            }
            let newest = rows
                .iter()
                .map(|r| chats[r.chat].created_ms)
                .max()
                .unwrap_or(0);
            let best_rank = rows.iter().filter_map(|r| rank(chats[r.chat].id)).min();
            let section = Section {
                id: if group.is_empty() {
                    UNGROUPED.to_owned()
                } else {
                    group.to_owned()
                },
                title: title_of(Some(group).filter(|g| !g.is_empty()))
                    .unwrap_or(OTHER)
                    .to_owned(),
                rows,
            };
            (newest, best_rank, section)
        })
        .collect();
    // Newest created first, then manual order, then title.
    sections.sort_by(|(na, ra, a), (nb, rb, b)| {
        nb.cmp(na)
            .then_with(|| match (ra, rb) {
                (Some(ra), Some(rb)) => ra.cmp(rb),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
            .then_with(|| a.title.cmp(&b.title))
    });
    let mut sections: Vec<Section> = sections.into_iter().map(|(_, _, s)| s).collect();
    // Each section once, by ID: one of one's own and one shared with one can
    // share a title.
    let mut ids: HashSet<String> = sections.iter().map(|s| s.id.clone()).collect();
    let mut empty: Vec<Section> = Vec::new();
    for (id, title) in inputs.empty {
        if ids.insert((*id).to_owned()) {
            empty.push(Section {
                id: (*id).to_owned(),
                title: (*title).to_owned(),
                rows: Vec::new(),
            });
        }
    }
    // Chats first, then pinned projects in pin order, then the rest, those
    // with chats before those with none.
    let pin = |title: &str| inputs.projects.iter().position(|p| *p == title);
    let mut top: Vec<Section> = Vec::new();
    for pool in [&mut sections, &mut empty] {
        if let Some(at) = pool
            .iter()
            .position(|s| !inputs.chats.is_empty() && s.id == inputs.chats)
        {
            top.insert(0, pool.remove(at));
        }
    }
    let mut pinned: Vec<Section> = Vec::new();
    for pool in [&mut sections, &mut empty] {
        let mut kept = Vec::new();
        for section in pool.drain(..) {
            if pin(&section.title).is_some() {
                pinned.push(section);
            } else {
                kept.push(section);
            }
        }
        *pool = kept;
    }
    pinned.sort_by_key(|s| pin(&s.title));
    top.extend(pinned);
    top.extend(sections);
    top.extend(empty);
    List {
        master,
        sections: top,
    }
}

/// A team beneath its manager, at any depth.
struct Beneath<'a, 'b> {
    chats: &'a [Chat<'b>],
    members: &'a HashMap<usize, Vec<usize>>,
    bands: &'a [Band],
    order: &'a dyn Fn(&usize, &usize) -> Ordering,
}

impl Beneath<'_, '_> {
    fn everyone(&self, id: usize, out: &mut Vec<usize>) {
        for &member in self.members.get(&id).into_iter().flatten() {
            if !out.contains(&member) {
                out.push(member);
                self.everyone(member, out);
            }
        }
    }

    /// Beneath the deepest level, the rest of a team shows at that level. A
    /// row at the deepest level is marked against its listed manager's
    /// project; past it, against the head of the team it shows beneath.
    fn rows(&self, manager: usize, depth: u32, rows: &mut Vec<Row>) {
        let row = |member: usize| Row {
            chat: member,
            depth,
            band: self.bands[member],
            managed_by: None,
            elsewhere: self.chats[member].group != self.chats[manager].group,
        };
        if depth >= DEEPEST {
            let mut all = Vec::new();
            self.everyone(manager, &mut all);
            all.sort_by(self.order);
            rows.extend(all.into_iter().map(row));
            return;
        }
        let mut team = self.members.get(&manager).cloned().unwrap_or_default();
        team.sort_by(self.order);
        for member in team {
            rows.push(row(member));
            self.rows(member, depth + 1, rows);
        }
    }
}
