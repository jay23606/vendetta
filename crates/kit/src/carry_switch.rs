//! An endpoint switch as both apps follow it ([`crate::carry`]): the chats
//! as the old endpoint named them until the new one's snapshot is in, then
//! the moves; chats the new endpoint names by no `fleet_key` yet wait for it
//! to, for [`WAIT_MS`] at most, as a coordinator just back names a chat only
//! once its worker lists it again. The app keeps the timer. Its cases are
//! `fixtures/kit/carry_switch.json`.

use crate::carry::{CarryTopic, carry};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

/// How long a chat waits for the new endpoint to name it.
pub const WAIT_MS: i64 = 60_000;

/// Where the old endpoint's chats are on the new one, and the drafts moved.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CarryMoves {
    /// Each old chat's counterpart; none when it has none there, so the list
    /// shows instead. A chat not named here stays as it is.
    pub opens: BTreeMap<String, Option<String>>,
    /// Old chats that wait for their counterpart: shown as they are.
    pub waiting: Vec<String>,
    /// Each draft under its chat's new id; a waiting chat's keeps its id.
    pub drafts: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct CarrySwitch {
    /// The chats as the old endpoint named them, while a switch waits for its snapshot.
    before: Option<Vec<CarryTopic>>,
    /// The chats the new endpoint did not name yet when its snapshot landed.
    waiting: Vec<CarryTopic>,
}

impl CarrySwitch {
    /// Whether some chat still waits for its counterpart.
    pub fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The endpoint changed: the chats as they were, unless an earlier switch
    /// still waits; chats still waiting from the last switch wait on the next
    /// endpoint instead.
    pub fn switched(&mut self, topics: &[CarryTopic]) {
        let held: Vec<CarryTopic> = self
            .waiting
            .drain(..)
            .filter(|old| !topics.iter().any(|topic| topic.id == old.id))
            .collect();
        let mut before = self.before.take().unwrap_or_else(|| topics.to_vec());
        before.extend(held);
        self.before = Some(before);
    }

    fn unnamed(before: &[CarryTopic], topics: &[CarryTopic]) -> Vec<CarryTopic> {
        if !topics.iter().any(|topic| topic.fleet_key.is_none()) {
            return Vec::new();
        }
        let keys: HashSet<&str> = topics
            .iter()
            .filter_map(|t| t.fleet_key.as_deref())
            .collect();
        before
            .iter()
            .filter(|old| {
                old.fleet_key
                    .as_deref()
                    .is_some_and(|key| !keys.contains(key))
            })
            .cloned()
            .collect()
    }

    fn moves(
        before: &[CarryTopic],
        after: &[CarryTopic],
        waiting: &[CarryTopic],
        drafts: &BTreeMap<String, String>,
    ) -> CarryMoves {
        let waits: HashSet<&str> = waiting.iter().map(|t| t.id.as_str()).collect();
        let opens = before
            .iter()
            .filter(|old| !waits.contains(old.id.as_str()))
            .map(|old| {
                let to = carry(Some(&old.id), &BTreeMap::new(), before, after).open;
                (old.id.clone(), to)
            })
            .collect();
        let (held, rest): (BTreeMap<_, _>, BTreeMap<_, _>) = drafts
            .iter()
            .map(|(key, text)| (key.clone(), text.clone()))
            .partition(|(key, _)| waits.contains(key.as_str()));
        let mut moved = carry(None, &rest, before, after).drafts;
        moved.extend(held);
        CarryMoves {
            opens,
            waiting: waiting.iter().map(|t| t.id.clone()).collect(),
            drafts: moved,
        }
    }

    /// The new endpoint's snapshot is in: the moves, or none when no switch
    /// waited. A chat whose `fleet_key` the new endpoint names on none, while
    /// some of its chats name none, waits for it ([`Self::named`]).
    pub fn landed(
        &mut self,
        topics: &[CarryTopic],
        drafts: &BTreeMap<String, String>,
    ) -> Option<CarryMoves> {
        let before = self.before.take()?;
        self.waiting = Self::unnamed(&before, topics);
        Some(Self::moves(&before, topics, &self.waiting, drafts))
    }

    /// The new endpoint named some waiting chats' `fleet_key`s since, or now
    /// names every chat's, so the rest have no counterpart: the moves of the
    /// chats that stopped waiting, or none.
    pub fn named(
        &mut self,
        topics: &[CarryTopic],
        drafts: &BTreeMap<String, String>,
    ) -> Option<CarryMoves> {
        if self.waiting.is_empty() {
            return None;
        }
        let previously = std::mem::take(&mut self.waiting);
        self.waiting = Self::unnamed(&previously, topics);
        if self.waiting.len() == previously.len() {
            return None;
        }
        let still: HashSet<&str> = self.waiting.iter().map(|t| t.id.as_str()).collect();
        let stopped: Vec<CarryTopic> = previously
            .iter()
            .filter(|t| !still.contains(t.id.as_str()))
            .cloned()
            .collect();
        Some(Self::moves(&stopped, topics, &self.waiting, drafts))
    }

    /// Stops waiting: what still waits has no counterpart, by its old ids.
    pub fn give_up(&mut self) -> Vec<String> {
        self.waiting.drain(..).map(|t| t.id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(tag = "do", rename_all = "snake_case")]
    enum Step {
        Switched {
            topics: Vec<CarryTopic>,
        },
        Landed {
            topics: Vec<CarryTopic>,
            #[serde(default)]
            drafts: BTreeMap<String, String>,
            moves: Option<serde_json::Value>,
        },
        Named {
            topics: Vec<CarryTopic>,
            #[serde(default)]
            drafts: BTreeMap<String, String>,
            moves: Option<serde_json::Value>,
        },
        GiveUp {
            gone: Vec<String>,
        },
    }

    #[derive(Deserialize)]
    struct Case {
        name: String,
        steps: Vec<Step>,
    }

    #[test]
    fn switches_carry_as_the_fixture_says() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../../fixtures/kit/carry_switch.json")).unwrap();
        for case in cases {
            let mut switch = CarrySwitch::default();
            for (at, step) in case.steps.into_iter().enumerate() {
                match step {
                    Step::Switched { topics } => switch.switched(&topics),
                    Step::Landed {
                        topics,
                        drafts,
                        moves,
                    } => {
                        let got = switch
                            .landed(&topics, &drafts)
                            .map(|m| serde_json::to_value(m).unwrap());
                        assert_eq!(got, moves, "{} step {at}", case.name);
                    }
                    Step::Named {
                        topics,
                        drafts,
                        moves,
                    } => {
                        let got = switch
                            .named(&topics, &drafts)
                            .map(|m| serde_json::to_value(m).unwrap());
                        assert_eq!(got, moves, "{} step {at}", case.name);
                    }
                    Step::GiveUp { gone } => {
                        assert_eq!(switch.give_up(), gone, "{} step {at}", case.name)
                    }
                }
            }
        }
    }
}
