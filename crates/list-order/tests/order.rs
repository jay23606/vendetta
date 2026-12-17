//! Replays `fixtures/list-order/order.json` (the groups, the manual order
//! within each, what never moves a row, the siblings a reorder may move one
//! among, pinned and empty projects) and the home and project-page cases of
//! `fixtures/kit/tree.json`, as the iOS kit built them, through the server's
//! order.
use serde_json::{Value, json};
use vendetta_list_order::{Band, Chat, Inputs, List, list};

fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../fixtures")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap())
        .collect()
}

fn chat(t: &Value) -> Chat<'_> {
    Chat {
        id: t["id"].as_str().unwrap(),
        group: t["group"].as_str(),
        master: t["master"].as_bool().unwrap_or(false),
        managers: strs(&t["managers"]),
        created_ms: t["created"].as_i64().unwrap(),
        declared: t["declared"].as_bool().unwrap_or(false),
        exited: t["state"] == "exited",
    }
}

fn pairs(value: &Value) -> Vec<(&str, &str)> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| (g[0].as_str().unwrap(), g[1].as_str().unwrap()))
        .collect()
}

fn build(case: &Value, chats: &[Chat], groups: &[(&str, &str)]) -> List {
    list(
        chats,
        &Inputs {
            groups,
            order: &strs(&case["order"]),
            pinned: &strs(&case["pinned"]),
            projects: &strs(&case["projects"]),
            empty: &pairs(&case["empty"]),
            chats: case["chats"].as_str().unwrap_or_default(),
        },
    )
}

fn shown(list: &List, chats: &[Chat]) -> Value {
    list.sections
        .iter()
        .map(|s| {
            let rows: Vec<String> = s
                .rows
                .iter()
                .map(|r| {
                    let mut row = format!("{}{}", "  ".repeat(r.depth as usize), chats[r.chat].id);
                    if r.band != Band::Live {
                        row.push_str(&format!(" [{}]", r.band.name()));
                    }
                    row
                })
                .collect();
            json!({"title": s.title, "rows": rows})
        })
        .collect()
}

/// The rows a reorder may move the row at `at` among: its depth's rows
/// beneath the same manager row, in its group.
fn siblings(rows: &[vendetta_list_order::Row], at: usize) -> Vec<usize> {
    let row = rows[at];
    let start = rows[..at]
        .iter()
        .rposition(|r| r.depth < row.depth)
        .map_or(0, |parent| parent + 1);
    (start..rows.len())
        .take_while(|&i| rows[i].depth >= row.depth)
        .filter(|&i| rows[i].depth == row.depth && rows[i].band == row.band)
        .collect()
}

#[test]
fn the_list_keeps_its_groups_and_order() {
    let fixture = fixture("list-order/order.json");
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let groups = pairs(case.get("groups").unwrap_or(&fixture["groups"]));
        let topics = case["topics"].as_array().unwrap();
        let chats: Vec<Chat> = topics.iter().map(chat).collect();
        let built = build(case, &chats, &groups);
        assert_eq!(shown(&built, &chats), case["sections"], "{name}");

        for change in case["same"].as_array().into_iter().flatten() {
            let changed: Vec<Value> = topics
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
            let moved: Vec<Chat> = changed.iter().map(chat).collect();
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
            let ids: Vec<&str> = siblings(&section.rows, at)
                .into_iter()
                .map(|i| chats[section.rows[i].chat].id)
                .collect();
            assert_eq!(ids, strs(&sibling["rows"]), "{name}: siblings of {at}");
        }
    }
}

/// Each row `{id, depth}`, with `managedBy` and `elsewhere` when set, as
/// `fixtures/kit/tree.json` writes them.
fn kit_rows(rows: &[vendetta_list_order::Row], chats: &[Chat]) -> Value {
    rows.iter()
        .map(|r| {
            let mut row = json!({"id": chats[r.chat].id, "depth": r.depth});
            if let Some(manager) = r.managed_by {
                row["managedBy"] = json!(chats[manager].id);
            }
            if r.elsewhere {
                row["elsewhere"] = json!(true);
            }
            row
        })
        .collect()
}

/// Home with exited chats shown, under each set of pinned projects, and each
/// project's page, are the sections the iOS kit built: the same rows in the
/// same order, and a project's page its section of home.
#[test]
fn the_list_is_home_as_the_kit_built_it() {
    let fixture = fixture("kit/tree.json");
    let groups: Vec<(&str, &str)> = fixture["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g["id"].as_str().unwrap(), g["name"].as_str().unwrap()))
        .collect();
    for (number, case) in fixture["cases"].as_array().unwrap().iter().enumerate() {
        let topics = case["topics"].as_array().unwrap();
        let chats: Vec<Chat> = topics.iter().map(chat).collect();
        for result in case["results"].as_array().unwrap() {
            let query = &result["query"];
            if query["exited"] != true || query["filter"] != "" {
                continue;
            }
            for (pins, want) in fixture["pins"]
                .as_array()
                .unwrap()
                .iter()
                .zip(result["pinned"].as_array().unwrap())
            {
                let built = list(
                    &chats,
                    &Inputs {
                        groups: &groups,
                        projects: &strs(&pins["projects"]),
                        chats: groups
                            .iter()
                            .find(|(_, title)| *title == vendetta_list_order::CHATS)
                            .map_or("", |(id, _)| *id),
                        ..Default::default()
                    },
                );
                let sections: Vec<Value> = built
                    .sections
                    .iter()
                    .map(|s| json!({"id": s.id, "title": s.title, "rows": kit_rows(&s.rows, &chats)}))
                    .collect();
                match query["project"].as_str() {
                    None => {
                        assert_eq!(&Value::from(sections), want, "case {number} {pins}");
                        // The kit took the Master most recently active; the
                        // server takes a live one before an exited one.
                        let kit_master = result["master"].as_str();
                        let kit_exited = chats.iter().any(|c| Some(c.id) == kit_master && c.exited);
                        let live = chats.iter().any(|c| c.master && !c.exited);
                        if kit_exited && live {
                            assert!(!chats[built.master.unwrap()].exited, "case {number}");
                        } else {
                            assert_eq!(
                                built.master.map(|m| chats[m].id),
                                kit_master,
                                "case {number}"
                            );
                        }
                    }
                    Some(project) => {
                        let page = sections
                            .iter()
                            .filter(|s| s["title"] == project)
                            .cloned()
                            .collect::<Vec<_>>();
                        assert_eq!(Value::from(page), *want, "case {number} {project}");
                    }
                }
            }
        }
    }
}

/// The Master: one not exited first, then the newest created; the rest are in
/// no section.
#[test]
fn the_master_is_the_live_one_else_the_newest() {
    let chats = [
        Chat {
            id: "old",
            master: true,
            created_ms: 1,
            ..Default::default()
        },
        Chat {
            id: "new",
            master: true,
            created_ms: 3,
            exited: true,
            ..Default::default()
        },
        Chat {
            id: "mid",
            master: true,
            created_ms: 2,
            ..Default::default()
        },
    ];
    let built = list(&chats, &Inputs::default());
    assert_eq!(built.master, Some(2));
    assert!(built.sections.is_empty());
    let exited: Vec<Chat> = chats
        .iter()
        .cloned()
        .map(|c| Chat { exited: true, ..c })
        .collect();
    assert_eq!(list(&exited, &Inputs::default()).master, Some(1));
}
