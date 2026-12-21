//! Team nesting, folding, cross-project placement, and member row construction.

use super::super::*;

/// The members listed beneath each manager's row: panes, then agents
/// outside tmux, each marked when it is a copy, listed first beneath another
/// of its managers.
pub(super) type Nested = HashMap<Anchor, Members>;

/// One manager's members: panes, then agents outside tmux, each with
/// whether it is a copy.
pub(super) type Members = (Vec<(usize, bool)>, Vec<(usize, bool)>);

/// Between a copy's own key and the key of the row it is drawn beneath.
pub(in crate::ui) const BENEATH: &str = "\x1ebeneath\x1e";

/// Where the chooser remembers the teams folded.
const FOLDED_TEAMS: &str = "folded_teams";

/// The teams folded when a chooser last changed them.
pub(in crate::ui) fn load_folded_teams() -> HashSet<String> {
    serde_json::from_value(remembered_value(FOLDED_TEAMS)).unwrap_or_default()
}

/// A folded team as its manager's row shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::ui) struct TeamFold {
    /// Everyone beneath the manager, at any depth.
    pub(in crate::ui) members: usize,
    /// Approval when any of them waits on one, else Input when any asks.
    pub(in crate::ui) needs: Option<State>,
}

/// The row a manager's members show beneath: its pane, or its agent outside tmux.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::ui) enum Anchor {
    Pane(usize),
    Hostless(usize),
}

pub(super) struct TeamsShown {
    pub nested: Nested,
    pub moved: HashSet<usize>,
    pub moved_hostless: HashSet<usize>,
}

pub(super) struct MemberTree<'a> {
    pub project: &'a str,
    pub project_keys: &'a HashMap<String, String>,
    pub hostless_projects: &'a [String],
    pub nested: &'a Nested,
}

impl App {
    /// The manager whose team this row heads, when it has one shown or folded.
    pub(in crate::ui) fn row_team(&self, index: usize) -> Option<String> {
        let row = self.rows.get(index)?;
        let anchor = match (row.kind, row.pane, row.hostless()) {
            (Kind::Pane, Some(pane), _) => Anchor::Pane(pane),
            (_, _, Some(hostless)) => Anchor::Hostless(hostless),
            // A folded tab is the row of the one manager it shows.
            (Kind::Window, Some(pane), _) if !self.is_expanded(&row.key) => Anchor::Pane(pane),
            _ => return None,
        };
        let manager = self.anchor_manager(anchor)?;
        let heads = self.team_folds.contains_key(&manager)
            || self
                .rows
                .iter()
                .any(|other| other.parent.as_deref() == Some(row.key.as_str()));
        heads.then_some(manager)
    }

    /// The selection's other place, for a member whose project is none of
    /// its managers': from its own row, its oldest listed manager; from its
    /// row beneath a manager, its own. The conversation, and the footer's
    /// word for it.
    pub(in crate::ui) fn other_place(&self) -> Option<(String, &'static str)> {
        let row = self.rows.get(self.selected)?;
        let key = self.row_conversation(row)?;
        if !self.elsewhere(&key, &self.conversation_project(&key)?) {
            return None;
        }
        if row.key.contains(BENEATH) {
            return Some((key, "its project"));
        }
        let manager = self
            .teams
            .managers_of(&key)
            .iter()
            .find(|manager| self.conversation_project(manager).is_some())?;
        Some((manager.clone(), "manager"))
    }

    /// Selects the selection's other place, unfolding its project and tab.
    pub(in crate::ui) fn go_other_place(&mut self) {
        let Some((target, _)) = self.other_place() else {
            self.error =
                "Only a member in another project than its managers is listed in two places."
                    .into();
            return;
        };
        let Some(project) = self.conversation_project(&target) else {
            return;
        };
        self.focus = Focus::Tree;
        self.unfilter_to(&project);
        // Its most specific row, as `origin_row` picks one; its own before a copy.
        let find = |app: &Self| {
            app.rows
                .iter()
                .enumerate()
                .filter(|(_, row)| app.row_conversation(row).as_ref() == Some(&target))
                .max_by_key(|(index, row)| {
                    (
                        !row.key.contains(BENEATH),
                        match row.kind {
                            Kind::Session => 0,
                            Kind::Window => 1,
                            Kind::Pane => 2,
                        },
                        std::cmp::Reverse(*index),
                    )
                })
                .map(|(index, _)| index)
        };
        let mut found = find(self);
        // A folded tab of several agents names none: unfold it.
        if found.is_none()
            && let Some(pane) = self.panes.iter().find(|pane| {
                pane.agents
                    .iter()
                    .any(|agent| self.teams.key(agent) == Some(target.as_str()))
            })
        {
            let window = format!(
                "{}\x1f{:?}/{}",
                self.pane_group(pane),
                pane.server,
                pane.window
            );
            self.expanded.insert(window, true);
            self.rebuild();
            found = find(self);
        }
        // An exited manager with no row of its own: its history entry.
        let history = || {
            self.history_rows
                .iter()
                .position(|i| self.conversation(&self.history[*i]) == target)
        };
        match found {
            Some(row) => {
                self.selected = row;
                self.keep_visible();
            }
            None if let Some(position) = history() => {
                self.focus = Focus::History;
                self.history_selected = position;
                self.keep_visible();
            }
            None => {
                self.error = format!(
                    "{} is not in the list; Esc clears the search and filters.",
                    self.teams.name(&target)
                );
            }
        }
    }

    /// Folds or unfolds a manager's team, remembered for the next chooser.
    pub(in crate::ui) fn toggle_team(&mut self, manager: String) {
        if !self.folded_teams.remove(&manager) {
            self.folded_teams.insert(manager);
        }
        let mut folded: Vec<&String> = self.folded_teams.iter().collect();
        folded.sort();
        remember_value(FOLDED_TEAMS, serde_json::json!(folded));
        self.rebuild();
    }

    /// The manager whose members show beneath this row.
    pub(in crate::ui) fn anchor_manager(&self, anchor: Anchor) -> Option<String> {
        match anchor {
            Anchor::Pane(i) => self.panes.get(i)?.agents.iter().find_map(|agent| {
                self.teams
                    .key(agent)
                    .filter(|key| self.teams.managers.contains(*key))
                    .map(str::to_owned)
            }),
            Anchor::Hostless(i) => self
                .teams
                .key(self.unplaced.get(i)?)
                .filter(|key| self.teams.managers.contains(*key))
                .map(str::to_owned),
        }
    }

    /// How many are listed beneath `anchor`, at any depth, each once, and the
    /// most urgent of what they need from the owner: an approval, else a question.
    pub(super) fn team_summary(
        &self,
        nested: &Nested,
        anchor: Anchor,
        seen: &mut HashSet<Anchor>,
    ) -> TeamFold {
        let mut fold = TeamFold::default();
        let Some((panes, hostless)) = nested.get(&anchor) else {
            return fold;
        };
        let members = panes
            .iter()
            .map(|(i, _)| Anchor::Pane(*i))
            .chain(hostless.iter().map(|(i, _)| Anchor::Hostless(*i)));
        for member in members {
            if !seen.insert(member) {
                continue;
            }
            fold.members += 1;
            let states: Vec<State> = match member {
                Anchor::Pane(i) => self.panes[i].agents.iter().map(|a| a.state).collect(),
                Anchor::Hostless(i) => vec![self.unplaced[i].state],
            };
            for state in states {
                fold.needs = match (fold.needs, state) {
                    (_, State::Approval) | (Some(State::Approval), _) => Some(State::Approval),
                    (_, State::Input) | (Some(State::Input), _) => Some(State::Input),
                    _ => None,
                };
            }
            let below = self.team_summary(nested, member, seen);
            fold.members += below.members;
            fold.needs = match (fold.needs, below.needs) {
                (Some(State::Approval), _) | (_, Some(State::Approval)) => Some(State::Approval),
                (Some(State::Input), _) | (_, Some(State::Input)) => Some(State::Input),
                _ => None,
            };
        }
        fold
    }

    /// Which members show beneath their manager, by its row, and so leave
    /// their own place. A manager's row is shown when its project is
    /// unfolded: its pane's row, or, folded, its tab's when every other
    /// agent there is its member; or its row outside tmux. Members show
    /// beneath it wherever they run, in the tree's order; the rest stay where
    /// they are. A member whose project is none of its managers' stays in
    /// its own place too, its rows beneath them copies.
    pub(super) fn teams_shown(
        &self,
        sessions: &[(String, Vec<usize>, String)],
        hostless: &HashMap<String, Vec<usize>>,
    ) -> TeamsShown {
        let mut nested: Nested = HashMap::new();
        let (mut moved, mut moved_hostless) = (HashSet::new(), HashSet::new());
        if self.teams.managed_by.is_empty() {
            return TeamsShown {
                nested,
                moved,
                moved_hostless,
            };
        }
        let mut anchors: HashMap<String, Anchor> = HashMap::new();
        for (session, members, _) in sessions {
            if !self.is_expanded(session) {
                continue;
            }
            let mut windows: std::collections::BTreeMap<(String, String), Vec<usize>> =
                std::collections::BTreeMap::new();
            for &i in members {
                let pane = &self.panes[i];
                windows
                    .entry((pane.server.clone(), pane.window.clone()))
                    .or_default()
                    .push(i);
            }
            for ((server, window), panes) in windows {
                // As the tree lays the tab out, with every pane it holds.
                let key = format!("{session}\x1f{server:?}/{window}");
                let expanded = self.expanded_as(
                    &key,
                    panes.len() > 1
                        && panes
                            .iter()
                            .any(|i| self.panes[*i].managed_project.is_some()),
                );
                for &i in &panes {
                    for agent in &self.panes[i].agents {
                        let Some(manager) = self
                            .teams
                            .key(agent)
                            .filter(|key| self.teams.managers.contains(*key))
                        else {
                            continue;
                        };
                        let alone = panes.iter().filter(|other| **other != i).all(|other| {
                            self.panes[*other].agents.iter().all(|agent| {
                                self.teams
                                    .key(agent)
                                    .is_some_and(|key| self.teams.under(key, manager))
                            })
                        });
                        if expanded || alone {
                            anchors.entry(manager.to_owned()).or_insert(Anchor::Pane(i));
                        }
                    }
                }
            }
            for &index in hostless.get(session).into_iter().flatten() {
                if let Some(manager) = self
                    .teams
                    .key(&self.unplaced[index])
                    .filter(|key| self.teams.managers.contains(*key))
                {
                    anchors
                        .entry(manager.to_owned())
                        .or_insert(Anchor::Hostless(index));
                }
            }
        }
        if anchors.is_empty() {
            return TeamsShown {
                nested,
                moved,
                moved_hostless,
            };
        }
        // A manager listed beneath its own manager is the row its members
        // go beneath, at any depth.
        loop {
            let mut added = false;
            let mut anchor = |key: Option<&str>, managers: &[String], at: Anchor| {
                if let Some(key) = key
                    && self.teams.managers.contains(key)
                    && !anchors.contains_key(key)
                    && managers.iter().any(|manager| anchors.contains_key(manager))
                {
                    anchors.insert(key.to_owned(), at);
                    added = true;
                }
            };
            for (session, members, _) in sessions {
                for &i in members {
                    for agent in &self.panes[i].agents {
                        anchor(
                            self.teams.key(agent),
                            self.teams.agent_managers(agent),
                            Anchor::Pane(i),
                        );
                    }
                }
                for &index in hostless.get(session).into_iter().flatten() {
                    let agent = &self.unplaced[index];
                    anchor(
                        self.teams.key(agent),
                        self.teams.agent_managers(agent),
                        Anchor::Hostless(index),
                    );
                }
            }
            if !added {
                break;
            }
        }
        // Beneath each of its managers' rows, oldest first; the first holds
        // its own row, the rest copies.
        let placed = |managers: &[String], own: Anchor| -> Vec<Anchor> {
            let mut list: Vec<Anchor> = Vec::new();
            for manager in managers {
                if let Some(&anchor) = anchors.get(manager)
                    && anchor != own
                    && !list.contains(&anchor)
                {
                    list.push(anchor);
                }
            }
            list
        };
        let mut seen = HashSet::new();
        for (session, members, _) in sessions {
            let mut members = members.clone();
            members.sort_by_key(|i| (self.panes[*i].window_index, self.panes[*i].index));
            for i in members {
                let pane = &self.panes[i];
                let Some(managers) = pane
                    .agents
                    .iter()
                    .map(|agent| self.teams.agent_managers(agent))
                    .find(|managers| managers.iter().any(|m| anchors.contains_key(m)))
                else {
                    continue;
                };
                let list = placed(managers, Anchor::Pane(i));
                if list.is_empty() {
                    continue;
                }
                let elsewhere = pane.agents.iter().any(|agent| {
                    self.teams
                        .key(agent)
                        .is_some_and(|key| self.elsewhere(key, self.pane_project(pane)))
                });
                if !elsewhere {
                    moved.insert(i);
                }
                // A linked tab shows its panes in each session; list them once.
                if seen.insert((pane.server.clone(), pane.id.clone())) {
                    for (n, anchor) in list.into_iter().enumerate() {
                        nested
                            .entry(anchor)
                            .or_default()
                            .0
                            .push((i, n > 0 || elsewhere));
                    }
                }
            }
            for &index in hostless.get(session).into_iter().flatten() {
                let managers = self.teams.agent_managers(&self.unplaced[index]);
                let list = placed(managers, Anchor::Hostless(index));
                if list.is_empty() {
                    continue;
                }
                let agent = &self.unplaced[index];
                let elsewhere = self
                    .teams
                    .key(agent)
                    .is_some_and(|key| self.elsewhere(key, &self.unplaced_project(agent)));
                if !elsewhere {
                    moved_hostless.insert(index);
                }
                for (n, anchor) in list.into_iter().enumerate() {
                    nested
                        .entry(anchor)
                        .or_default()
                        .1
                        .push((index, n > 0 || elsewhere));
                }
            }
        }
        TeamsShown {
            nested,
            moved,
            moved_hostless,
        }
    }

    /// Whether the member `key` of `project` has managers, none of them in
    /// `project`: a manager no longer listed anywhere counts as elsewhere.
    pub(in crate::ui) fn elsewhere(&self, key: &str, project: &str) -> bool {
        let managers = self.teams.managers_of(key);
        !managers.is_empty()
            && managers
                .iter()
                .all(|manager| self.conversation_project(manager).as_deref() != Some(project))
    }

    /// The project of a listed conversation: its live agent's, else its
    /// latest history entry's.
    pub(in crate::ui) fn conversation_project(&self, key: &str) -> Option<String> {
        for pane in &self.panes {
            if pane
                .agents
                .iter()
                .any(|agent| self.teams.key(agent) == Some(key))
            {
                return Some(self.pane_project(pane).to_owned());
            }
        }
        if let Some(agent) = self
            .unplaced
            .iter()
            .find(|agent| self.teams.key(agent) == Some(key))
        {
            return Some(self.unplaced_project(agent));
        }
        self.history
            .iter()
            .find(|entry| self.conversation(entry) == key)
            .map(|entry| entry.project.clone())
    }

    /// The rows of a manager's members beneath its row `parent`, each
    /// targeting its own pane, named with its project when not `project`, the
    /// one they are listed in; a member that manages has its own beneath it.
    pub(super) fn member_rows(
        &self,
        (panes, hostless): &Members,
        parent: &str,
        tree: &MemberTree<'_>,
        depth: usize,
        copies: bool,
    ) -> Vec<Row> {
        // Deeper than any team the worker keeps loops; it stops here.
        const DEEPEST: usize = 32;
        let beneath = |anchor: Anchor, key: &str, copy: bool, rows: &mut Vec<Row>| {
            if depth < DEEPEST
                && let Some(team) = tree.nested.get(&anchor)
            {
                rows.extend(self.member_rows(team, key, tree, depth + 1, copy));
            }
        };
        let named = |own: &str, title: String| {
            if own == tree.project {
                title
            } else {
                format!("{own} / {title}")
            }
        };
        let mut rows = Vec::new();
        // A copy beneath another manager has a key of its own, as has
        // everyone beneath a copy.
        let copied = |key: String, copy: bool| {
            if copy {
                format!("{key}{BENEATH}{parent}")
            } else {
                key
            }
        };
        for &(i, copy) in panes {
            let copy = copy || copies;
            let p = &self.panes[i];
            let mut title = titles(p.agents.iter());
            if title.is_empty() {
                title = p.agents.first().map_or_else(
                    || p.window_name.clone(),
                    |agent| crate::harnesses::name(agent.provider.as_str()),
                );
            }
            // Its own pane row's key, so selection and tags follow it.
            let key = copied(
                format!(
                    "{}\x1f{:?}/{}.{}",
                    tree.project_keys[self.pane_project(p)],
                    p.server,
                    p.window,
                    p.id
                ),
                copy,
            );
            rows.push(Row {
                key: key.clone(),
                parent: Some(parent.to_owned()),
                kind: Kind::Pane,
                pane: Some(i),
                archive: None,
                members: vec![i],
                agents: vec![],
                label: named(self.pane_project(p), title),
            });
            beneath(Anchor::Pane(i), &key, copy, &mut rows);
        }
        for &(index, copy) in hostless {
            let copy = copy || copies;
            let agent = &self.unplaced[index];
            let key = copied(format!("hostless:{}:{}", agent.provider, agent.pid), copy);
            rows.push(Row {
                key: key.clone(),
                parent: Some(parent.to_owned()),
                kind: Kind::Window,
                pane: None,
                archive: None,
                members: vec![],
                agents: vec![index],
                label: named(
                    &tree.hostless_projects[index],
                    if agent.title.is_empty() {
                        agent.provider.to_string()
                    } else {
                        agent.title.clone()
                    },
                ),
            });
            beneath(Anchor::Hostless(index), &key, copy, &mut rows);
        }
        rows
    }
}
