//! The owner's pins as a change makes them before the server answers, the
//! same on every device (docs/protocol.md, `set_pin`), and the list as a pin
//! moves its row at once.
use crate::chat::Pinned;
use crate::chat_list;
use vendetta_app_wire::{ChatList, ListBand};
use vendetta_list_order as order;

/// A change to the owner's pins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinChange<'a> {
    /// An agent, by its chat.
    Agent { topic: &'a str, pinned: bool },
    /// A project by name, `before` the pinned project it names (its own
    /// name: the end).
    Project {
        project: &'a str,
        pinned: bool,
        before: Option<&'a str>,
    },
}

/// The pins after `change`, as the server makes them: an agent pins at the
/// end, and a pinned one pinned again stays where it is; a project before the pinned
/// project `before` names, else at the end, and a pinned one named again
/// moves only when given `before`. Unpinning drops it.
pub fn with_pin(pins: &Pinned, change: &PinChange) -> Pinned {
    let mut next = pins.clone();
    match *change {
        PinChange::Agent { topic, pinned } => {
            let listed = pins.agents.iter().any(|t| t == topic);
            if !pinned {
                next.agents.retain(|t| t != topic);
            } else if !listed {
                next.agents.push(topic.to_owned());
            }
        }
        PinChange::Project {
            project,
            pinned,
            before,
        } => {
            if !pinned {
                next.projects.retain(|p| p != project);
            } else if !(pins.projects.iter().any(|p| p == project) && before.is_none()) {
                next.projects.retain(|p| p != project);
                let at = before
                    .and_then(|b| next.projects.iter().position(|p| p == b))
                    .unwrap_or(next.projects.len());
                next.projects.insert(at, project.to_owned());
            }
        }
    }
    next
}

/// The list as a pin or unpin of `topic` shows it before the server's comes
/// back: pinned, it follows its level's pinned rows; unpinned, it leads the
/// rest, read as `band` until the server places it.
pub fn pin_moved(list: &ChatList, topic: &str, pinned: bool, band: ListBand) -> ChatList {
    let Some(si) = list
        .sections
        .iter()
        .position(|s| s.rows.iter().any(|r| r.topic == topic))
    else {
        return list.clone();
    };
    let rows = &list.sections[si].rows;
    let at = rows
        .iter()
        .position(|r| r.topic == topic)
        .unwrap_or_default();
    // Every band of its level beneath the same manager: the run it may move across.
    let levels: Vec<(u32, ())> = rows.iter().map(|r| (r.depth, ())).collect();
    let run = order::siblings(&levels, at);
    let others: Vec<&str> = run
        .iter()
        .map(|&i| rows[i].topic.as_str())
        .filter(|t| *t != topic)
        .collect();
    let lead = run
        .iter()
        .filter(|&&i| rows[i].topic != topic && rows[i].band == ListBand::Pinned)
        .count();
    let mut wanted = others[..lead].to_vec();
    wanted.push(topic);
    wanted.extend(&others[lead..]);
    let mut next = chat_list::moved(list, &wanted);
    let want = if pinned { ListBand::Pinned } else { band };
    for row in &mut next.sections[si].rows {
        if row.topic == topic {
            row.band = want;
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn pins(v: &Value) -> Pinned {
        serde_json::from_value(v.clone()).unwrap()
    }

    #[test]
    fn pins_match_the_fixture() {
        let cases: Value =
            serde_json::from_str(include_str!("../../../fixtures/kit/pins.json")).unwrap();
        for case in cases["pins"].as_array().unwrap() {
            let change = &case["change"];
            let pinned = change["pinned"].as_bool().unwrap();
            let change = match change["agent"].as_str() {
                Some(topic) => PinChange::Agent { topic, pinned },
                None => PinChange::Project {
                    project: change["project"].as_str().unwrap(),
                    pinned,
                    before: change["before"].as_str(),
                },
            };
            assert_eq!(
                with_pin(&pins(&case["from"]), &change),
                pins(&case["to"]),
                "{}",
                case["name"]
            );
        }
        for case in cases["moved"].as_array().unwrap() {
            let list: ChatList = serde_json::from_value(case["list"].clone()).unwrap();
            let band: ListBand = serde_json::from_value(case["band"].clone()).unwrap();
            let moved = pin_moved(
                &list,
                case["topic"].as_str().unwrap(),
                case["pinned"].as_bool().unwrap(),
                band,
            );
            let want: ChatList = serde_json::from_value(case["shown"].clone()).unwrap();
            assert_eq!(moved, want, "{}", case["name"]);
        }
    }
}
