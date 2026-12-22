//! Replays `fixtures/list-order/views.json`: the rows left shown while exited
//! chats hide, search, and what Mark as read covers.
use serde_json::{Value, json};
use vendetta_list_order::{Place, covers, covers_all, matching, shown};

fn fixture() -> Value {
    let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../fixtures/list-order/views.json");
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

/// A row written `  id *`: its chat, depth, and whether it is elsewhere.
fn row(text: &str) -> (&str, u32, bool) {
    let trimmed = text.trim_start();
    let depth = ((text.len() - trimmed.len()) / 2) as u32;
    match trimmed.strip_suffix(" *") {
        Some(id) => (id, depth, true),
        None => (trimmed, depth, false),
    }
}

fn written(id: &str, depth: u32, elsewhere: bool) -> String {
    format!(
        "{}{id}{}",
        "  ".repeat(depth as usize),
        if elsewhere { " *" } else { "" }
    )
}

#[test]
fn hidden_rows_go_and_the_rest_keep_their_order() {
    for case in fixture()["shown"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let hidden = strs(&case["hidden"]);
        let sections: Vec<(Option<&str>, Vec<Place>)> = case["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let rows = strs(&s["rows"])
                    .into_iter()
                    .map(|text| {
                        let (chat, depth, elsewhere) = row(text);
                        Place {
                            chat,
                            depth,
                            elsewhere,
                            hidden: hidden.contains(&chat),
                            group: case["groups"][chat].as_str(),
                        }
                    })
                    .collect();
                (s["group"].as_str(), rows)
            })
            .collect();
        let borrowed: Vec<(Option<&str>, &[Place])> = sections
            .iter()
            .map(|(g, rows)| (*g, rows.as_slice()))
            .collect();
        let got: Vec<Vec<String>> = shown(&borrowed)
            .iter()
            .zip(&sections)
            .map(|(kept, (_, rows))| {
                kept.iter()
                    .map(|s| written(rows[s.index].chat, s.depth, s.elsewhere))
                    .collect()
            })
            .collect();
        assert_eq!(json!(got), case["want"], "{name}");
    }
}

#[test]
fn a_search_keeps_matching_rows_with_their_teams_and_managers() {
    for case in fixture()["matching"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let rows: Vec<(&str, u32, bool)> = strs(&case["rows"]).into_iter().map(row).collect();
        let matched = strs(&case["matched"]);
        let depths: Vec<u32> = rows.iter().map(|r| r.1).collect();
        let hits: Vec<bool> = rows.iter().map(|r| matched.contains(&r.0)).collect();
        let got: Vec<String> = matching(&depths, &hits)
            .into_iter()
            .map(|i| written(rows[i].0, rows[i].1, rows[i].2))
            .collect();
        assert_eq!(json!(got), case["want"], "{name}");
    }
}

#[test]
fn mark_as_read_follows_the_lists_nesting() {
    for case in fixture()["covers"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let sections: Vec<Vec<(&str, u32)>> = case["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                strs(s)
                    .into_iter()
                    .map(|t| {
                        let (id, depth, _) = row(t);
                        (id, depth)
                    })
                    .collect()
            })
            .collect();
        let borrowed: Vec<&[(&str, u32)]> = sections.iter().map(Vec::as_slice).collect();
        let projects: Vec<usize> = case["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_u64().unwrap() as usize)
            .collect();
        assert_eq!(
            covers(&borrowed, &strs(&case["chats"]), &projects),
            strs(&case["want"]),
            "{name}"
        );
        assert_eq!(
            covers_all(case["master"].as_str(), &borrowed, &strs(&case["everyone"])),
            strs(&case["all"]),
            "{name}"
        );
    }
}

#[test]
fn a_reorder_moves_siblings_with_their_teams_into_their_places() {
    use vendetta_list_order::moved;
    // a, its member m; b; c, beneath b; d.
    let keys = ["a", "m", "b", "c", "d"];
    let depths = [0, 1, 0, 1, 0];
    let shown = |order: Vec<usize>| order.into_iter().map(|i| keys[i]).collect::<Vec<_>>();
    assert_eq!(
        shown(moved(&depths, &keys, &["b", "a"])),
        ["b", "c", "a", "m", "d"]
    );
    // Siblings elsewhere stay; the moved ones take the places they held.
    assert_eq!(
        shown(moved(&depths, &keys, &["d", "a"])),
        ["d", "b", "c", "a", "m"]
    );
    // Beneath one manager alone.
    let keys = ["a", "x", "y", "x"];
    let order = moved(&[0, 1, 1, 0], &keys, &["y", "x"]);
    assert_eq!(
        order.iter().map(|&i| keys[i]).collect::<Vec<_>>(),
        ["a", "y", "x", "x"]
    );
    assert_eq!(order, [0, 2, 1, 3]);
}
