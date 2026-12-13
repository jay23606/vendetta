//! Replays `fixtures/kit/list_order.json`: the list's groups (pinned,
//! declared, live, exited), the manual order within each, what never moves a
//! row, the siblings a reorder may move one among, and the pinned projects.
mod common;

use serde_json::{Value, json};
use vendetta_kit::chat::{Chat, Pinned};
use vendetta_kit::models::AgentState;
use vendetta_kit::tree::{self, KitBand, KitTree, Query, TreeTopic};

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap())
        .collect()
}

fn topic(t: &Value) -> TreeTopic<'_> {
    TreeTopic {
        id: t["id"].as_str().unwrap(),
        title: t["id"].as_str().unwrap(),
        state: AgentState::parse(t["state"].as_str().unwrap()),
        group: t["group"].as_str(),
        master: false,
        managers: strs(&t["managers"]),
        activity: t["activity"]
            .as_i64()
            .unwrap_or(t["created"].as_i64().unwrap()),
        created_ms: t["created"].as_i64().unwrap(),
        declared: t["declared"].as_bool().unwrap_or(false),
        start: false,
        unread: t["unread"].as_bool().unwrap_or(false),
        place: "",
    }
}

fn build(case: &Value, topics: &[TreeTopic], groups: &[(&str, &str)]) -> KitTree {
    let starting = strs(&case["starting"]);
    let order = strs(&case["order"]);
    let pinned = strs(&case["pinned"]);
    let built = tree::tree(
        topics,
        groups,
        &Query {
            filter: "",
            exited: true,
            starting: &starting,
            project: None,
            order: &order,
            pinned: &pinned,
        },
    );
    tree::arrange(&built, &strs(&case["projects"]))
}

fn shown(tree: &KitTree, topics: &[TreeTopic]) -> Value {
    tree.sections
        .iter()
        .map(|s| {
            let rows: Vec<String> = s
                .rows
                .iter()
                .map(|r| {
                    let mut row =
                        format!("{}{}", "  ".repeat(r.depth as usize), topics[r.index()].id);
                    let band = r.band.expect("a built row has its group");
                    if band != KitBand::Live {
                        row.push_str(&format!(" [{}]", band.name()));
                    }
                    row
                })
                .collect();
            json!({"title": s.title, "rows": rows})
        })
        .collect()
}

#[test]
fn the_list_keeps_its_groups_and_order() {
    let fixture = common::kit("list_order");
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let groups_value = case.get("groups").unwrap_or(&fixture["groups"]);
        let groups: Vec<(&str, &str)> = groups_value
            .as_array()
            .unwrap()
            .iter()
            .map(|g| (g[0].as_str().unwrap(), g[1].as_str().unwrap()))
            .collect();
        let topics_value = case["topics"].as_array().unwrap();
        let topics: Vec<TreeTopic> = topics_value.iter().map(topic).collect();
        let built = build(case, &topics, &groups);
        assert_eq!(shown(&built, &topics), case["sections"], "{name}");

        for change in case["same"].as_array().into_iter().flatten() {
            let changed: Vec<Value> = topics_value
                .iter()
                .map(|t| {
                    let mut t = t.clone();
                    if let Some(patch) = change.get(t["id"].as_str().unwrap()) {
                        for (k, v) in patch.as_object().unwrap() {
                            t[k] = v.clone();
                        }
                    }
                    t
                })
                .collect();
            let moved: Vec<TreeTopic> = changed.iter().map(topic).collect();
            assert_eq!(
                shown(&build(case, &moved, &groups), &moved),
                case["sections"],
                "{name}: {change} moved a row"
            );
        }

        for sibling in case["siblings"].as_array().into_iter().flatten() {
            let section = built
                .sections
                .iter()
                .find(|s| s.title == sibling["section"].as_str().unwrap())
                .unwrap();
            let at = sibling["at"].as_u64().unwrap() as usize;
            let ids: Vec<&str> = tree::siblings(&section.rows, at)
                .into_iter()
                .map(|i| topics[section.rows[i].index()].id)
                .collect();
            assert_eq!(ids, strs(&sibling["rows"]), "{name}: siblings of {at}");
        }
    }
}

#[test]
fn siblings_past_the_end_are_none_and_rows_without_a_group_count_as_one() {
    assert!(tree::siblings(&[], 0).is_empty());
    let rows: Vec<tree::KitTreeRow> = [0, 1, 1, 0]
        .iter()
        .enumerate()
        .map(|(i, &depth)| tree::KitTreeRow {
            topic: i as u32,
            depth,
            ..Default::default()
        })
        .collect();
    assert_eq!(tree::siblings(&rows, 3), [0, 3]);
    assert_eq!(tree::siblings(&rows, 2), [1, 2]);
}

#[test]
fn the_engine_keeps_the_owners_pins_from_the_snapshot_and_the_event() {
    let mut chat = Chat::default();
    chat.apply(
        &json!({"type": "snapshot", "epoch": "e1", "seq": 1, "device": "d1",
        "features": {}, "topics": [], "groups": [], "messages": [],
        "pinned": {"agents": ["a", "b"], "projects": ["alpha"]}}),
    );
    assert!(chat.take_changes().pinned);
    assert_eq!(
        chat.state.pinned,
        Pinned {
            agents: vec!["a".into(), "b".into()],
            projects: vec!["alpha".into()],
        }
    );
    chat.apply(&json!({"type": "pinned", "seq": 2, "agents": ["b"], "projects": []}));
    assert!(chat.take_changes().pinned);
    assert_eq!(chat.state.pinned.agents, ["b"]);
    assert!(chat.state.pinned.projects.is_empty());
    // A snapshot without pins holds none.
    chat.apply(
        &json!({"type": "snapshot", "epoch": "e1", "seq": 3, "device": "d1",
        "features": {}, "topics": [], "groups": [], "messages": []}),
    );
    assert_eq!(chat.state.pinned, Pinned::default());
    // Saved and loaded with the rest.
    chat.apply(&json!({"type": "pinned", "seq": 4, "agents": ["c"], "projects": ["beta"]}));
    let mut loaded = Chat::default();
    assert!(loaded.load_meta(&chat.save_meta()));
    assert_eq!(loaded.state.pinned, chat.state.pinned);
}
