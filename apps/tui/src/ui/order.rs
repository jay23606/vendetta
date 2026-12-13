//! Pins and the steady order: the list order every client shows (`docs/protocol.md`,
//! List order), and pinning from the tree.

use super::*;
use vendetta_kit::tree::KitBand;

/// The owner's pins and manual agent order, as `pins` and `agent_order` read,
/// and when each conversation was created.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Order {
    /// Pinned conversations, in the order pinned.
    pub(super) agents: Vec<String>,
    /// Pinned projects by name, in the owner's pin order.
    pub(super) projects: Vec<String>,
    /// The manual agent order, by conversation.
    pub(super) manual: Vec<String>,
    /// When each listed conversation was created, by conversation.
    pub(super) created: HashMap<String, i64>,
}

impl Order {
    /// Takes `pins`'s reply; one that does not read changes nothing.
    pub(super) fn read_pins(&mut self, reply: &serde_json::Value) {
        let names = |field: &str| -> Option<Vec<String>> {
            Some(
                reply[field]
                    .as_array()?
                    .iter()
                    .filter_map(|name| name.as_str().filter(|name| !name.is_empty()))
                    .map(str::to_owned)
                    .collect(),
            )
        };
        if let (Some(agents), Some(projects)) = (names("agents"), names("projects")) {
            self.agents = agents;
            self.projects = projects;
        }
    }

    /// Takes `agent_order`'s reply.
    pub(super) fn read_manual(&mut self, reply: &serde_json::Value) {
        if let Some(order) = reply["order"].as_array() {
            self.manual = order
                .iter()
                .filter_map(|key| key.as_str())
                .map(str::to_owned)
                .collect();
        }
    }

    pub(super) fn agent_pinned(&self, key: &str) -> bool {
        self.agents.iter().any(|pinned| pinned == key)
    }

    pub(super) fn project_pin(&self, name: &str) -> Option<usize> {
        self.projects.iter().position(|pinned| pinned == name)
    }

    /// Where a conversation sorts within its group: those the manual order
    /// does not hold first, newest created first, then those it holds, in it.
    fn within(&self, keys: &[String]) -> (bool, i64) {
        match keys
            .iter()
            .filter_map(|key| self.manual.iter().position(|held| held == key))
            .min()
        {
            Some(at) => (true, at as i64),
            None => (
                false,
                -keys
                    .iter()
                    .filter_map(|key| self.created.get(key))
                    .max()
                    .copied()
                    .unwrap_or(0),
            ),
        }
    }
}

/// A pin in flight: the worker's pins after it, or why it failed.
pub(super) type PinOutcome = std::result::Result<(serde_json::Value, String), String>;

/// A project's place among its peers in the steady order, after the Master
/// and Chats: pinned ones in pin order, then the rest, the one whose newest
/// conversation was created last first.
pub(super) fn steady_projects(
    order: &Order,
    (name_a, newest_a): (&str, i64),
    (name_b, newest_b): (&str, i64),
) -> std::cmp::Ordering {
    match (order.project_pin(name_a), order.project_pin(name_b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => newest_b.cmp(&newest_a),
    }
}

/// A row's place among its siblings in the steady order: the project file's
/// row, then schedules, then agents in the kit's groups (pinned, declared,
/// live, exited), a tab with no agent after the live ones, each group in the
/// manual order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    class: u8,
    band: KitBand,
    agentless: bool,
    held: bool,
    at: i64,
}

impl App {
    /// The conversations a row stands for: its archive's, its declared
    /// agent's, or its agents'.
    fn row_keys(&self, row: &Row) -> Vec<String> {
        if let Some(entry) = row.archive.and_then(|index| self.history.get(index)) {
            return vec![self.conversation(entry)];
        }
        if let Some((_, agent)) = self.placeholder(row) {
            return agent.conversation_key.iter().cloned().collect();
        }
        if row.kind == Kind::Session {
            return Vec::new();
        }
        row_agents(row, &self.panes, &self.unplaced)
            .filter_map(|agent| self.teams.key(agent))
            .map(str::to_owned)
            .collect()
    }

    /// Whether a row's conversation, or a project row's project, is pinned.
    pub(super) fn row_pinned(&self, row: &Row) -> bool {
        if row.kind == Kind::Session {
            return self.teams.order.project_pin(&row.label).is_some();
        }
        self.row_keys(row)
            .iter()
            .any(|key| self.teams.order.agent_pinned(key))
    }

    fn place(&self, row: &Row) -> Place {
        let class = if row.key.starts_with(crate::project_file_ui::FILE_ROW_PREFIX) {
            0
        } else if row.key.starts_with("cron:") || row.key.ends_with(PAST_SCHEDULES) {
            1
        } else {
            2
        };
        if class < 2 {
            return Place {
                class,
                band: KitBand::default(),
                agentless: false,
                held: false,
                at: 0,
            };
        }
        let keys = self.row_keys(row);
        let order = &self.teams.order;
        let placeholder = self.placeholder(row).is_some();
        let band = self.row_band(row, &keys);
        let agentless = keys.is_empty() && !placeholder && row.archive.is_none();
        let (held, at) = order.within(&keys);
        Place {
            class,
            band,
            agentless,
            held,
            at,
        }
    }

    /// The group a row's agent is listed in: the first that matches.
    fn row_band(&self, row: &Row, keys: &[String]) -> KitBand {
        if keys.iter().any(|key| self.teams.order.agent_pinned(key)) {
            KitBand::Pinned
        } else if self.placeholder(row).is_some()
            || keys.iter().any(|key| self.teams.declared.contains_key(key))
        {
            KitBand::Declared
        } else if row.archive.is_some() {
            KitBand::Exited
        } else {
            KitBand::Live
        }
    }

    /// A project's rows in the steady order, at every level: its top rows,
    /// and each agent's members beneath it. A tab of several panes keeps its
    /// panes' order.
    pub(super) fn steady(&self, rows: Vec<Row>, parent: &str) -> Vec<Row> {
        let mut units: Vec<Vec<Row>> = Vec::new();
        for row in rows {
            match units.last_mut() {
                Some(unit) if row.parent.as_deref() != Some(parent) => unit.push(row),
                _ => units.push(vec![row]),
            }
        }
        let units: Vec<Vec<Row>> = units
            .into_iter()
            .map(|mut unit| {
                let beneath = unit.split_off(1);
                if !beneath.is_empty() {
                    let head = &unit[0];
                    let beneath = if head.members.len() > 1 {
                        // A tab's panes stay in order; those beneath them sort.
                        self.steady_each(beneath, &head.key)
                    } else {
                        self.steady(beneath, &head.key)
                    };
                    unit.extend(beneath);
                }
                unit
            })
            .collect();
        let mut units = units;
        units.sort_by_cached_key(|unit| self.place(&unit[0]));
        units.into_iter().flatten().collect()
    }

    /// `rows`, beneath `parent`, in their order, each row's own beneath it
    /// in the steady order.
    fn steady_each(&self, rows: Vec<Row>, parent: &str) -> Vec<Row> {
        let mut out = Vec::new();
        let mut unit: Vec<Row> = Vec::new();
        let flush = |unit: &mut Vec<Row>, out: &mut Vec<Row>| {
            if unit.is_empty() {
                return;
            }
            let beneath = unit.split_off(1);
            let key = unit[0].key.clone();
            out.append(unit);
            out.extend(self.steady(beneath, &key));
        };
        for row in rows {
            if row.parent.as_deref() == Some(parent) {
                flush(&mut unit, &mut out);
            }
            unit.push(row);
        }
        flush(&mut unit, &mut out);
        out
    }

    /// The newest a conversation of these was created.
    pub(super) fn newest_created<'a>(&self, keys: impl Iterator<Item = &'a str>) -> i64 {
        keys.filter_map(|key| self.teams.order.created.get(key))
            .max()
            .copied()
            .unwrap_or(0)
    }

    /// The pin key: pins the selected agent or project, or unpins it.
    pub(super) fn toggle_pin(&mut self, socket: &std::path::Path) {
        if self.pinning.is_some() {
            self.error = "A pin is still under way.".into();
            return;
        }
        let history = (self.focus == Focus::History).then(|| {
            self.selected_history()
                .map(|entry| self.conversation(entry))
        });
        let Some(row) = self.rows.get(self.selected).filter(|_| history.is_none()) else {
            match history.flatten() {
                Some(key) => self.pin_agent(socket, key, None),
                None => self.error = "Select an agent or a project to pin.".into(),
            }
            return;
        };
        if row.kind == Kind::Session {
            if row.key == MASTER_GROUP || row.label == vendetta_protocol::CHATS {
                self.error = "The Master and Chats are always first.".into();
                return;
            }
            let pinned = self.teams.order.project_pin(&row.label).is_some();
            let name = row.label.clone();
            self.send_pin(
                socket,
                serde_json::json!({"project": name, "pinned": !pinned}),
                &name,
            );
            return;
        }
        let keys = self.row_keys(row);
        let [key] = keys.as_slice() else {
            self.error = "Select one agent to pin.".into();
            return;
        };
        let label = row.label.clone();
        self.pin_agent(socket, key.clone(), Some(label));
    }

    /// Pins the conversation `key`, or unpins it.
    fn pin_agent(&mut self, socket: &std::path::Path, key: String, label: Option<String>) {
        let pinned = self.teams.order.agent_pinned(&key);
        let name = self
            .teams
            .names
            .get(&key)
            .cloned()
            .or(label)
            .unwrap_or_else(|| "the agent".into());
        self.send_pin(
            socket,
            serde_json::json!({"agent": key, "pinned": !pinned}),
            &name,
        );
    }

    fn send_pin(&mut self, socket: &std::path::Path, params: serde_json::Value, name: &str) {
        let on = params["pinned"] == true;
        self.notice = if on { "Pinning…" } else { "Unpinning…" }.into();
        let socket = socket.to_path_buf();
        let said = format!(
            "{} {}.",
            if on { "Pinned" } else { "Unpinned" },
            clean(name)
        );
        self.pinning = Some(crate::background(move || {
            crate::server::shared(&socket)
                .and_then(|server| server.call("set_pin", params))
                .map(|reply| (reply, said))
                .map_err(|error| format!("Pin failed: {error:#}"))
        }));
    }

    /// Takes a finished pin's outcome, if one came.
    pub(super) fn poll_pin(&mut self) {
        let Some(outcome) = self.pinning.as_ref().and_then(|r| r.try_recv().ok()) else {
            return;
        };
        self.pinning = None;
        match outcome {
            Ok((reply, said)) => {
                self.notice = said;
                // The worker's `pins` event confirms it; show it now.
                self.teams.order.read_pins(&reply);
                self.rebuild();
            }
            Err(error) => self.error = error,
        }
    }
}
