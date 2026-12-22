//! The server's chat list (docs/app-protocol.md, Chat list) as both apps show
//! it: the views they derive from it without reordering, from
//! `vendetta-list-order`, the same rules the chooser uses.
use std::collections::HashMap;
use vendetta_app_wire::{ChatList, ListRow, ListSection};
use vendetta_list_order as order;

/// The group of a section's own project: its ID, unless it is no group's.
fn section_group(section: &ListSection) -> Option<&str> {
    (section.id != order::UNGROUPED && !section.id.starts_with("project:"))
        .then_some(section.id.as_str())
}

/// The list with exited chats hidden: `hidden` the chats that hide, `groups`
/// each chat's project group. Rows beneath hidden ones move up; a chat shows
/// once among moved rows; every section stays.
pub fn shown(list: &ChatList, hidden: &[&str], groups: &[(&str, Option<&str>)]) -> ChatList {
    let group: HashMap<&str, Option<&str>> = groups.iter().copied().collect();
    let places: Vec<(Option<&str>, Vec<order::Place>)> = list
        .sections
        .iter()
        .map(|section| {
            let rows = section
                .rows
                .iter()
                .map(|row| order::Place {
                    chat: &row.topic,
                    depth: row.depth,
                    elsewhere: row.elsewhere,
                    hidden: hidden.contains(&row.topic.as_str()),
                    group: group.get(row.topic.as_str()).copied().flatten(),
                })
                .collect();
            (section_group(section), rows)
        })
        .collect();
    let borrowed: Vec<(Option<&str>, &[order::Place])> = places
        .iter()
        .map(|(g, rows)| (*g, rows.as_slice()))
        .collect();
    let kept = order::shown(&borrowed);
    ChatList {
        master: list.master.clone(),
        sections: list
            .sections
            .iter()
            .zip(kept)
            .map(|(section, kept)| ListSection {
                id: section.id.clone(),
                title: section.title.clone(),
                rows: kept
                    .into_iter()
                    .map(|s| ListRow {
                        depth: s.depth,
                        elsewhere: s.elsewhere,
                        ..section.rows[s.index].clone()
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// The rows a reorder may move a row among, by index: list-order's.
pub use vendetta_list_order::siblings;

/// The list as a reorder shows it before the server's comes back: in each
/// section, `topics`, siblings in the order asked, each with the rows beneath
/// it, take the places their blocks held.
pub fn moved(list: &ChatList, topics: &[&str]) -> ChatList {
    let mut list = list.clone();
    for section in &mut list.sections {
        let depths: Vec<u32> = section.rows.iter().map(|r| r.depth).collect();
        let keys: Vec<&str> = section.rows.iter().map(|r| r.topic.as_str()).collect();
        let order = order::moved(&depths, &keys, topics);
        section.rows = order.iter().map(|&i| section.rows[i].clone()).collect();
    }
    list
}

/// What a search reads of a chat.
#[derive(Clone, Debug, Default)]
pub struct SearchChat<'a> {
    pub topic: &'a str,
    pub title: &'a str,
    /// Where it runs (`place::full`), empty when unnamed.
    pub place: &'a str,
    /// Its project's name.
    pub project: &'a str,
}

/// The list as a search shows it: on home a chat matches by title, place,
/// or project name, on a project's page (`home` false) by title, ignoring
/// case; the Master too, which stays only when it matches. A matching row keeps the rows beneath it; one that does not stays
/// while one beneath it matches. On home a section with no matching row stays
/// only when its name holds the query. An empty query keeps everything.
pub fn search(list: &ChatList, chats: &[SearchChat], query: &str, home: bool) -> ChatList {
    if query.trim_matches([' ', '\t']).is_empty() {
        return list.clone();
    }
    let by_topic: HashMap<&str, &SearchChat> = chats.iter().map(|c| (c.topic, c)).collect();
    let matches = |topic: &str| {
        by_topic.get(topic).is_some_and(|chat| {
            order::holds(chat.title, query)
                || (home && (order::holds(chat.place, query) || order::holds(chat.project, query)))
        })
    };
    ChatList {
        // The Master as any chat: shown when it matches.
        master: list.master.clone().filter(|master| matches(master)),
        sections: list
            .sections
            .iter()
            .filter_map(|section| {
                let depths: Vec<u32> = section.rows.iter().map(|r| r.depth).collect();
                let matched: Vec<bool> = section.rows.iter().map(|r| matches(&r.topic)).collect();
                let rows: Vec<ListRow> = order::matching(&depths, &matched)
                    .into_iter()
                    .map(|i| section.rows[i].clone())
                    .collect();
                (!home || !rows.is_empty() || order::holds(&section.title, query)).then(|| {
                    ListSection {
                        id: section.id.clone(),
                        title: section.title.clone(),
                        rows,
                    }
                })
            })
            .collect(),
    }
}

fn rows(list: &ChatList) -> Vec<Vec<(&str, u32)>> {
    list.sections
        .iter()
        .map(|s| s.rows.iter().map(|r| (r.topic.as_str(), r.depth)).collect())
        .collect()
}

/// What Mark as read covers, each chat once: each of `chats` itself, though
/// no row holds it (the Master), then its rows with every row beneath them,
/// wherever they are; then every row of the sections whose IDs `projects`
/// names.
pub fn read_covers(list: &ChatList, chats: &[&str], projects: &[&str]) -> Vec<String> {
    let rows = rows(list);
    let borrowed: Vec<&[(&str, u32)]> = rows.iter().map(Vec::as_slice).collect();
    let at: Vec<usize> = projects
        .iter()
        .filter_map(|id| list.sections.iter().position(|s| s.id == *id))
        .collect();
    order::covers(&borrowed, chats, &at)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// What Mark all as read covers, each chat once: the Master, every row in
/// list order, then each of `everyone` in no row.
pub fn read_all(list: &ChatList, everyone: &[&str]) -> Vec<String> {
    let rows = rows(list);
    let borrowed: Vec<&[(&str, u32)]> = rows.iter().map(Vec::as_slice).collect();
    order::covers_all(list.master.as_deref(), &borrowed, everyone)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// The list a server sends, chats by topic ID, as `vendetta-list-order`
/// computes it: for a test server such as the web's mock, which must order
/// chats as the worker does.
pub fn compute(chats: &[order::Chat], inputs: &order::Inputs) -> ChatList {
    let built = order::list(chats, inputs);
    let band = |band: order::Band| match band {
        order::Band::Pinned => vendetta_app_wire::ListBand::Pinned,
        order::Band::Declared => vendetta_app_wire::ListBand::Declared,
        order::Band::Live => vendetta_app_wire::ListBand::Live,
        order::Band::Exited => vendetta_app_wire::ListBand::Exited,
    };
    ChatList {
        master: built.master.map(|m| chats[m].id.to_owned()),
        sections: built
            .sections
            .iter()
            .map(|section| ListSection {
                id: section.id.clone(),
                title: section.title.clone(),
                rows: section
                    .rows
                    .iter()
                    .map(|row| ListRow {
                        topic: chats[row.chat].id.to_owned(),
                        depth: row.depth,
                        band: band(row.band),
                        managed_by: row.managed_by.map(|m| chats[m].id.to_owned()),
                        elsewhere: row.elsewhere,
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::KitBand;

    fn fixture() -> serde_json::Value {
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../fixtures/list-order/views.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn row(text: &str) -> ListRow {
        let trimmed = text.trim_start();
        let (topic, elsewhere) = match trimmed.strip_suffix(" *") {
            Some(id) => (id, true),
            None => (trimmed, false),
        };
        ListRow {
            topic: topic.to_owned(),
            depth: ((text.len() - trimmed.len()) / 2) as u32,
            band: Default::default(),
            managed_by: None,
            elsewhere,
        }
    }

    fn written(row: &ListRow) -> String {
        let mark = if row.elsewhere { " *" } else { "" };
        format!("{}{}{mark}", "  ".repeat(row.depth as usize), row.topic)
    }

    /// The shared fixture's hide cases, through the list both apps hold.
    #[test]
    fn hiding_is_the_shared_rule() {
        for case in fixture()["shown"].as_array().unwrap() {
            let list = ChatList {
                master: None,
                sections: case["sections"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| ListSection {
                        id: s["group"].as_str().unwrap().to_owned(),
                        title: String::new(),
                        rows: s["rows"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|r| row(r.as_str().unwrap()))
                            .collect(),
                    })
                    .collect(),
            };
            let hidden: Vec<&str> = case["hidden"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h.as_str().unwrap())
                .collect();
            let groups: Vec<(&str, Option<&str>)> = case["groups"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(t, g)| (t.as_str(), g.as_str()))
                .collect();
            let got: Vec<Vec<String>> = shown(&list, &hidden, &groups)
                .sections
                .iter()
                .map(|s| s.rows.iter().map(written).collect())
                .collect();
            assert_eq!(serde_json::json!(got), case["want"], "{}", case["name"]);
        }
    }

    /// Home matches a project's name; its page only titles.
    #[test]
    fn home_search_matches_the_project_and_a_page_only_titles() {
        let list = ChatList {
            master: None,
            sections: vec![ListSection {
                id: "g1".into(),
                title: "shop".into(),
                rows: vec![row("a"), row("  b")],
            }],
        };
        let chats = [
            SearchChat {
                topic: "a",
                title: "lead",
                place: "",
                project: "shop",
            },
            SearchChat {
                topic: "b",
                title: "worker",
                place: "box",
                project: "shop",
            },
        ];
        assert_eq!(search(&list, &chats, "SHOP", true), list);
        assert!(
            search(&list, &chats, "shop", false).sections[0]
                .rows
                .is_empty()
        );
        let found = search(&list, &chats, "box", true);
        assert_eq!(found.sections[0].rows.len(), 2);
        assert!(search(&list, &chats, "zz", true).sections.is_empty());
    }

    #[test]
    fn chats_is_the_wires() {
        assert_eq!(order::CHATS, vendetta_app_wire::CHATS);
    }

    #[test]
    fn a_reorder_moves_the_lists_blocks_and_a_master_covers_itself() {
        let row = |topic: &str, depth: u32| ListRow {
            topic: topic.into(),
            depth,
            band: vendetta_app_wire::ListBand::Live,
            managed_by: None,
            elsewhere: false,
        };
        let list = ChatList {
            master: Some("boss".into()),
            sections: vec![ListSection {
                id: "g".into(),
                title: "g".into(),
                rows: vec![row("a", 0), row("m", 1), row("b", 0)],
            }],
        };
        let topics = |list: &ChatList| -> Vec<String> {
            list.sections[0]
                .rows
                .iter()
                .map(|r| r.topic.clone())
                .collect()
        };
        assert_eq!(topics(&moved(&list, &["b", "a"])), ["b", "a", "m"]);
        assert_eq!(
            siblings(&[(0, None::<KitBand>), (1, None), (0, None)], 2),
            [0, 2]
        );
        assert_eq!(read_covers(&list, &["boss", "a"], &[]), ["boss", "a", "m"]);
    }

    #[test]
    fn the_master_shows_in_a_search_only_when_it_matches() {
        let list = ChatList {
            master: Some("boss".into()),
            sections: Vec::new(),
        };
        let chats = [SearchChat {
            topic: "boss",
            title: "Master",
            ..SearchChat::default()
        }];
        assert_eq!(
            search(&list, &chats, "mas", true).master.as_deref(),
            Some("boss")
        );
        assert_eq!(search(&list, &chats, "recipes", true).master, None);
        assert_eq!(
            search(&list, &chats, "", true).master.as_deref(),
            Some("boss")
        );
    }
}
