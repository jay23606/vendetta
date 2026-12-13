//! Replays `fixtures/kit/tree.json`: the chat list, project pages, pins,
//! searches, and Simple mode's lists as the iOS kit built them.
mod common;

use serde_json::{Value, json};
use vendetta_kit::models::AgentState;
use vendetta_kit::tree::{self, KitTreeRow, Query, TreeTopic};

fn fixture() -> Value {
    common::kit("tree")
}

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

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn the_list_is_built_as_on_ios() {
    let mut fixture = fixture();
    let update = std::env::var_os("UPDATE_FIXTURE").is_some();
    let groups_owned: Vec<(String, String)> = fixture["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["id"].as_str().unwrap().to_owned(),
                g["name"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let groups: Vec<(&str, &str)> = groups_owned
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    let pins_list = fixture["pins"].as_array().unwrap().clone();
    let searches_list: Vec<String> = strs(&fixture["searches"])
        .into_iter()
        .map(str::to_owned)
        .collect();
    for case in fixture["cases"].as_array_mut().unwrap() {
        let topics_val = case["topics"].as_array().unwrap().clone();
        let topics: Vec<TreeTopic> = topics_val
            .iter()
            .map(|t| TreeTopic {
                id: t["id"].as_str().unwrap(),
                title: t["title"].as_str().unwrap(),
                state: AgentState::parse(t["state"].as_str().unwrap()),
                group: t["group"].as_str(),
                master: t["master"].as_bool().unwrap_or(false),
                managers: t["managers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m.as_str())
                    .collect(),
                activity: t["created"].as_i64().unwrap(),
                created_ms: t["created"].as_i64().unwrap(),
                declared: t["declared"].as_bool().unwrap_or(false),
                start: t["start"].as_bool().unwrap_or(false),
                unread: t["unread"].as_bool().unwrap_or(false),
                place: t["place"].as_str().unwrap_or_default(),
            })
            .collect();
        for result in case["results"].as_array_mut().unwrap() {
            let q = result["query"].clone();
            let starting = strs(&q["starting"]);
            let query = Query {
                filter: q["filter"].as_str().unwrap(),
                exited: q["exited"].as_bool().unwrap(),
                starting: &starting,
                project: q["project"].as_str(),
                order: &[],
                pinned: &[],
            };
            let built = tree::tree(&topics, &groups, &query);
            let sections: Vec<Value> = built
                .sections
                .iter()
                .map(|s| json!({"id": s.id, "title": s.title, "rows": rows(&s.rows, &topics)}))
                .collect();
            if update {
                result["sections"] = Value::from(sections);
                result["master"] = json!(built.master.map(|m| topics[m as usize].id));
                let pinned: Vec<Value> = pins_list
                    .iter()
                    .map(|pins| {
                        let arranged = tree::arrange(&built, &strs(&pins["projects"]));
                        Value::from(
                            arranged
                                .sections
                                .iter()
                                .map(|s| {
                                    json!({"id": s.id, "title": s.title, "rows": rows(&s.rows, &topics)})
                                })
                                .collect::<Vec<Value>>(),
                        )
                    })
                    .collect();
                result["pinned"] = Value::from(pinned);
                let mut searched = Vec::new();
                let mut live_out = Vec::new();
                for section in &built.sections {
                    for query in &searches_list {
                        let found = tree::matching(&section.rows, &topics, query);
                        searched.push(rows(&found, &topics));
                    }
                    let (alive, ended) = tree::live_and_ended(&section.rows, &topics, &starting);
                    live_out.push(
                        json!({"live": rows(&alive, &topics), "ended": rows(&ended, &topics)}),
                    );
                }
                result["searched"] = Value::from(searched);
                result["live"] = Value::from(live_out);
                continue;
            }
            assert_eq!(Value::from(sections), result["sections"], "{q}");
            assert_eq!(
                json!(built.master.map(|m| topics[m as usize].id)),
                result["master"],
                "{q}"
            );
            for (pins, want) in pins_list.iter().zip(result["pinned"].as_array().unwrap()) {
                let arranged = tree::arrange(&built, &strs(&pins["projects"]));
                let sections: Vec<Value> = arranged
                    .sections
                    .iter()
                    .map(|s| json!({"id": s.id, "title": s.title, "rows": rows(&s.rows, &topics)}))
                    .collect();
                assert_eq!(&Value::from(sections), want, "{q} {pins}");
            }
            let mut searched = result["searched"].as_array().unwrap().iter();
            for (section, live) in built
                .sections
                .iter()
                .zip(result["live"].as_array().unwrap())
            {
                for query in &searches_list {
                    let found = tree::matching(&section.rows, &topics, query);
                    assert_eq!(
                        &rows(&found, &topics),
                        searched.next().unwrap(),
                        "{q} {query:?}"
                    );
                }
                let (alive, ended) = tree::live_and_ended(&section.rows, &topics, &starting);
                assert_eq!(rows(&alive, &topics), live["live"], "{q}");
                assert_eq!(rows(&ended, &topics), live["ended"], "{q}");
            }
            for (section, simple) in built
                .sections
                .iter()
                .zip(result["simple"].as_array().unwrap())
            {
                let chats = tree::simple_chats(&section.rows, &topics);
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
    if update {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/kit/tree.json");
        std::fs::write(&path, serde_json::to_string(&fixture).unwrap()).unwrap();
    }
}

#[test]
fn a_member_of_several_managers_shows_beneath_each() {
    let topic = |id: &'static str, managers: Vec<&'static str>, activity: i64| TreeTopic {
        id,
        title: id,
        state: AgentState::Idle,
        group: Some("g"),
        master: false,
        managers,
        activity,
        created_ms: activity,
        declared: false,
        start: false,
        unread: false,
        place: "",
    };
    let topics = vec![
        topic("lead", vec![], 30),
        topic("other", vec![], 20),
        topic("both", vec!["lead", "other"], 10),
        topic("sub", vec!["both"], 5),
        // Each other's manager: the worker never makes it; neither nests.
        topic("x", vec!["y"], 2),
        topic("y", vec!["x"], 1),
    ];
    let query = Query {
        filter: "",
        exited: true,
        starting: &[],
        project: None,
        order: &[],
        pinned: &[],
    };
    let built = tree::tree(&topics, &[("g", "G")], &query);
    assert_eq!(
        rows(&built.sections[0].rows, &topics),
        json!([
            {"id": "lead", "depth": 0}, {"id": "both", "depth": 1}, {"id": "sub", "depth": 2},
            {"id": "other", "depth": 0}, {"id": "both", "depth": 1}, {"id": "sub", "depth": 2},
            {"id": "x", "depth": 0}, {"id": "y", "depth": 0},
        ])
    );
    // A project's page brings in a member any of whose managers it shows.
    let elsewhere = vec![
        topic("lead", vec![], 30),
        TreeTopic {
            group: Some("h"),
            ..topic("both", vec!["away", "lead"], 10)
        },
        TreeTopic {
            group: Some("h"),
            ..topic("away", vec![], 5)
        },
    ];
    let page = tree::tree(
        &elsewhere,
        &[("g", "G"), ("h", "H")],
        &Query {
            project: Some("G"),
            ..query
        },
    );
    assert_eq!(
        rows(&page.sections[0].rows, &elsewhere),
        json!([{"id": "lead", "depth": 0}, {"id": "both", "depth": 1, "elsewhere": true}])
    );
}

#[test]
fn a_starting_chat_stays_listed_whatever_its_state_so_retry_is_reachable() {
    let topic = |id: &'static str, state: AgentState, start: bool| TreeTopic {
        id,
        title: id,
        state,
        group: Some("g"),
        master: false,
        managers: vec![],
        activity: 1,
        created_ms: 1,
        declared: false,
        start,
        unread: false,
        place: "",
    };
    let topics = vec![
        // A failed start is exited, with its Retry.
        topic("failed", AgentState::Exited, true),
        topic("launching", AgentState::Starting, true),
        topic("ended", AgentState::Exited, false),
    ];
    let query = Query {
        filter: "",
        exited: false,
        starting: &[],
        project: None,
        order: &[],
        pinned: &[],
    };
    let built = tree::tree(&topics, &[("g", "G")], &query);
    let mut listed: Vec<&str> = built.sections[0]
        .rows
        .iter()
        .map(|row| topics[row.index()].id)
        .collect();
    listed.sort();
    assert_eq!(listed, ["failed", "launching"]);
}

#[test]
fn chats_is_the_first_section_below_the_master_ahead_of_pins() {
    let topic = |id: &'static str, group: &'static str, activity: i64, master: bool| TreeTopic {
        id,
        title: id,
        state: AgentState::Idle,
        group: Some(group),
        master,
        managers: Vec::new(),
        activity,
        created_ms: activity,
        declared: false,
        start: false,
        unread: false,
        place: "",
    };
    // The Master and a chat in Chats, quieter than the other projects.
    let topics = vec![
        topic("master", "c", 1, true),
        topic("weather", "c", 2, false),
        topic("release", "w", 50, false),
        topic("tests", "s", 40, false),
    ];
    let groups = [("c", tree::CHATS), ("w", "web"), ("s", "site")];
    let query = Query {
        filter: "",
        exited: true,
        starting: &[],
        project: None,
        order: &[],
        pinned: &[],
    };
    let built = tree::tree(&topics, &groups, &query);
    assert_eq!(built.master, Some(0));
    let titles = |tree: &tree::KitTree| -> Vec<String> {
        tree.sections.iter().map(|s| s.title.clone()).collect()
    };
    assert_eq!(titles(&built), ["Chats", "web", "site"]);
    // The Master is above every section, never a row of Chats.
    assert_eq!(
        rows(&built.sections[0].rows, &topics),
        json!([{"id": "weather", "depth": 0}])
    );
    // Pinned projects come next, never above Chats, even when Chats is pinned too.
    let pinned = tree::arrange(&built, &["site", "Chats"]);
    assert_eq!(titles(&pinned), ["Chats", "site", "web"]);
}

/// A finished task's agent replies and exits: its chat stays listed, exited
/// agents hidden, until that reply is read; read, it goes with the others.
#[test]
fn an_exited_chat_with_unread_stays_listed_until_read() {
    let topic = |id, state, unread| TreeTopic {
        id,
        title: id,
        state,
        group: Some("g1"),
        master: false,
        managers: Vec::new(),
        activity: 1,
        created_ms: 1,
        declared: false,
        start: false,
        unread,
        place: "",
    };
    let groups = [("g1", "alpha")];
    let listed = |topics: &[TreeTopic]| -> Vec<String> {
        let query = Query {
            filter: "",
            exited: false,
            starting: &[],
            project: None,
            order: &[],
            pinned: &[],
        };
        let built = tree::tree(topics, &groups, &query);
        built
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .map(|r| topics[r.index()].id.to_owned())
            .collect()
    };
    let unread = [
        topic("live", AgentState::Idle, false),
        topic("task", AgentState::Exited, true),
        topic("old", AgentState::Exited, false),
    ];
    let mut shown = listed(&unread);
    shown.sort();
    assert_eq!(shown, ["live", "task"]);
    let read = [
        topic("live", AgentState::Idle, false),
        topic("task", AgentState::Exited, false),
        topic("old", AgentState::Exited, false),
    ];
    assert_eq!(listed(&read), ["live"]);
}

#[test]
fn the_list_filter_finds_a_chat_by_where_it_runs() {
    let topic = |id: &'static str, place: &'static str| TreeTopic {
        id,
        title: id,
        state: AgentState::Idle,
        group: Some("g"),
        master: false,
        managers: vec![],
        activity: 1,
        created_ms: 1,
        declared: false,
        start: false,
        unread: false,
        place,
    };
    let topics = vec![
        topic("fix", "arch"),
        topic("docs", "mac"),
        topic("api", "arch · sandbox home"),
    ];
    let listed = |filter| {
        let query = Query {
            filter,
            exited: true,
            starting: &[],
            project: None,
            order: &[],
            pinned: &[],
        };
        let built = tree::tree(&topics, &[("g", "G")], &query);
        let mut ids: Vec<&str> = built
            .sections
            .iter()
            .flat_map(|section| section.rows.iter().map(|row| topics[row.index()].id))
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(listed("MAC"), ["docs"]);
    assert_eq!(listed("sandbox home"), ["api"]);
    assert_eq!(listed("arch"), ["api", "fix"]);
}

#[test]
fn live_agents_stay_in_created_desc_order_regardless_of_state_and_honor_manual_order() {
    let mk = |id: &'static str, state: AgentState, created_ms: i64, activity: i64| TreeTopic {
        id,
        title: id,
        state,
        group: Some("g"),
        master: false,
        managers: vec![],
        activity,
        created_ms,
        declared: false,
        start: false,
        unread: false,
        place: "",
    };
    // Oldest is Approval with huge activity; newest is Idle with tiny activity.
    // O1: newest created_ms stays on top, no jumping on state or activity.
    let topics = vec![
        mk("old", AgentState::Approval, 100, 9999),
        mk("mid", AgentState::Running, 200, 5000),
        mk("new", AgentState::Idle, 300, 1),
    ];
    let ids = |order: &[&str]| -> Vec<&str> {
        let built = tree::tree(
            &topics,
            &[("g", "G")],
            &Query {
                filter: "",
                exited: true,
                starting: &[],
                project: None,
                order,
                pinned: &[],
            },
        );
        built.sections[0]
            .rows
            .iter()
            .map(|r| topics[r.index()].id)
            .collect()
    };
    assert_eq!(ids(&[]), ["new", "mid", "old"]);
    // Manual order overrides default; an unordered new agent still lands on top.
    assert_eq!(ids(&["old", "mid", "new"]), ["old", "mid", "new"]);
    assert_eq!(ids(&["old", "mid"]), ["new", "old", "mid"]);
}

#[test]
fn project_sections_stay_stable_while_agents_run() {
    let mk = |id: &'static str, group: &'static str, created_ms: i64, activity: i64| TreeTopic {
        id,
        title: id,
        state: AgentState::Running,
        group: Some(group),
        master: false,
        managers: vec![],
        activity,
        created_ms,
        declared: false,
        start: false,
        unread: false,
        place: "",
    };
    let groups = [("g1", "alpha"), ("g2", "beta")];
    // beta has the newer agent (created_ms 200), alpha has higher activity (9999).
    // Sections must stay in created_ms desc order and never jump on activity.
    let topics = vec![mk("a1", "g1", 100, 9999), mk("b1", "g2", 200, 1)];
    let built = tree::tree(
        &topics,
        &groups,
        &Query {
            filter: "",
            exited: true,
            starting: &[],
            project: None,
            order: &[],
            pinned: &[],
        },
    );
    let titles: Vec<&str> = built.sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["beta", "alpha"]);
    // On equal created_ms, manual order breaks the tie.
    let tied = vec![mk("a1", "g1", 100, 1), mk("b1", "g2", 100, 9999)];
    let ordered = tree::tree(
        &tied,
        &groups,
        &Query {
            filter: "",
            exited: true,
            starting: &[],
            project: None,
            order: &["b1", "a1"],
            pinned: &[],
        },
    );
    let ordered_titles: Vec<&str> = ordered.sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(ordered_titles, ["beta", "alpha"]);
}
