//! Replays `fixtures/kit/tree.json`: a project's search, its live and ended
//! teams, and Simple mode's lists, over the sections the list holds.
mod common;

use serde_json::{Value, json};
use vendetta_kit::models::AgentState;
use vendetta_kit::tree::{self, KitTreeRow, TreeTopic};

/// Each row `{id, depth}`, with `managedBy` (the manager's ID) and `elsewhere` when set.
fn rows(rows: &[KitTreeRow], topics: &[TreeTopic]) -> Value {
    rows.iter()
        .map(|r| {
            let mut row = json!({"id": topics[r.index()].id, "depth": r.depth});
            if let Some(manager) = r.managed_by {
                row["managedBy"] = json!(topics[manager as usize].id);
            }
            if r.elsewhere {
                row["elsewhere"] = json!(true);
            }
            row
        })
        .collect()
}

/// A section's rows as the fixture writes them, topics by index.
fn read(rows: &Value, topics: &[TreeTopic]) -> Vec<KitTreeRow> {
    let index = |id: &str| topics.iter().position(|t| t.id == id).unwrap() as u32;
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| KitTreeRow {
            topic: index(r["id"].as_str().unwrap()),
            depth: r["depth"].as_u64().unwrap() as u32,
            managed_by: r["managedBy"].as_str().map(index),
            elsewhere: r["elsewhere"].as_bool().unwrap_or(false),
            band: None,
        })
        .collect()
}

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn searches_teams_and_simple_lists_read_as_on_ios() {
    let fixture = common::kit("tree");
    let searches = strs(&fixture["searches"]);
    for case in fixture["cases"].as_array().unwrap() {
        let topics: Vec<TreeTopic> = case["topics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| TreeTopic {
                id: t["id"].as_str().unwrap(),
                title: t["title"].as_str().unwrap(),
                state: AgentState::parse(t["state"].as_str().unwrap()),
                activity: t["created"].as_i64().unwrap(),
                declared: t["declared"].as_bool().unwrap_or(false),
            })
            .collect();
        for result in case["results"].as_array().unwrap() {
            let q = &result["query"];
            let starting = strs(&q["starting"]);
            let sections = result["sections"].as_array().unwrap();
            let mut searched = result["searched"].as_array().unwrap().iter();
            for ((section, live), simple) in sections
                .iter()
                .zip(result["live"].as_array().unwrap())
                .zip(result["simple"].as_array().unwrap())
            {
                let section = read(&section["rows"], &topics);
                for query in &searches {
                    let found = tree::matching(&section, &topics, query);
                    assert_eq!(
                        &rows(&found, &topics),
                        searched.next().unwrap(),
                        "{q} {query:?}"
                    );
                }
                let (alive, ended) = tree::live_and_ended(&section, &topics, &starting);
                assert_eq!(rows(&alive, &topics), live["live"], "{q}");
                assert_eq!(rows(&ended, &topics), live["ended"], "{q}");

                let chats = tree::simple_chats(&section, &topics);
                let ids: Vec<&str> = chats.iter().map(|c| topics[*c].id).collect();
                assert_eq!(json!(ids), simple["chats"], "{q}");
                let states: Vec<AgentState> = chats
                    .iter()
                    .map(|c| {
                        let topic = &topics[*c];
                        if topic.state == AgentState::Exited && starting.contains(&topic.id) {
                            AgentState::Starting
                        } else {
                            topic.state
                        }
                    })
                    .collect();
                let shown = tree::simple_shown(&states, false, tree::SIMPLE_LIMIT);
                let shown_ids: Vec<&str> = ids
                    .iter()
                    .zip(&shown)
                    .filter(|(_, s)| **s)
                    .map(|(id, _)| *id)
                    .collect();
                assert_eq!(json!(shown_ids), simple["shown"], "{q}");
                assert_eq!(
                    json!(shown.iter().filter(|s| !**s).count()),
                    simple["hidden"]
                );
            }
        }
    }
}
