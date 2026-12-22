//! Replays `fixtures/kit/read.json`: which chats Mark as read and Mark all as
//! read cover, over the list the server computes for its chats.
use serde_json::Value;
use std::path::Path;
use vendetta_kit::chat_list;
use vendetta_list_order as order;

fn strs(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn mark_as_read_covers_each_target_recursively() {
    let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../fixtures/kit/read.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let groups: Vec<(&str, &str)> = fixture["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| (g[0].as_str().unwrap(), g[1].as_str().unwrap()))
        .collect();
    let topics = fixture["topics"].as_array().unwrap();
    let chats: Vec<order::Chat> = topics
        .iter()
        .map(|t| order::Chat {
            id: t["id"].as_str().unwrap(),
            group: t["group"].as_str(),
            master: t["master"].as_bool().unwrap(),
            managers: strs(&t["managers"]),
            created_ms: t["activity"].as_i64().unwrap(),
            declared: false,
            exited: t["state"] == "exited",
        })
        .collect();
    let list = chat_list::compute(
        &chats,
        &order::Inputs {
            groups: &groups,
            order: &[],
            pinned: &[],
            projects: &[],
            empty: &[("chats", vendetta_kit::constants::CHATS)],
            chats: "chats",
        },
    );
    let cases = fixture["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let named = strs(&case["projects"]);
        let projects: Vec<&str> = list
            .sections
            .iter()
            .filter(|s| named.contains(&s.title.as_str()))
            .map(|s| s.id.as_str())
            .collect();
        let known = |id: &String| chats.iter().any(|c| c.id == id);
        let covered: Vec<String> = chat_list::read_covers(&list, &strs(&case["chats"]), &projects)
            .into_iter()
            .filter(known)
            .collect();
        assert_eq!(covered, strs(&case["covers"]), "{}", case["name"]);
    }
    let mut everyone: Vec<&str> = chats.iter().map(|c| c.id).collect();
    everyone.sort_unstable();
    assert_eq!(
        chat_list::read_all(&list, &everyone),
        strs(&fixture["all"]["covers"]),
        "mark all as read"
    );
}
