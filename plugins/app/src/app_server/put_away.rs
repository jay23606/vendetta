//! The chats the owner snoozed or settled leave the Overview as they leave the list. Only
//! messaging knows them, so it is the one place that decides it for every app: the dashboard's
//! page and nav entry (docs/dev/plugin-ui-dashboard.md) mark what counts agents, and this puts
//! those cards behind the page's `away` facet, words the line that shows them, and counts the
//! rest.
use crate::app::lifecycle::Away;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use vendetta_protocol::overview;

/// The facet that shows the cards put away.
const FACET: &str = "away";

/// Whether a node counts agents, so it follows their chats.
pub(super) fn counts(node: &Value) -> bool {
    !node["awake"].is_null()
}

/// Leaves a page's cards of chats put away out until asked for, and counts the others.
/// `nodes` hold every agent node of the page, as the worker has them.
pub(super) fn apply(nodes: &mut [&mut Value], away: &dyn Fn(&str) -> Option<Away>) {
    let (mut needs, mut working) = (0, 0);
    let (mut snoozed, mut settled) = (0, 0);
    // What the cards put away pass on: the line shows while a filter leaves one of them.
    let mut facets: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut search: BTreeSet<String> = BTreeSet::new();
    for node in nodes.iter_mut() {
        if node["kind"] != "agent" || node["facets"][FACET].is_null() {
            continue;
        }
        let put = away(overview::lane_key(&node["agent"]));
        let lane = node.as_object_mut().and_then(|node| node.remove("lane"));
        if let Some(lane) = lane {
            match put {
                None if overview::quiet(&node["agent"]) => {}
                None if lane == "needs" => needs += 1,
                None if lane == "working" => working += 1,
                None => {}
                Some(put) => {
                    match put {
                        Away::Snoozed => snoozed += 1,
                        Away::Settled => settled += 1,
                    }
                    for (facet, values) in node["facets"].as_object().into_iter().flatten() {
                        facets
                            .entry(facet.clone())
                            .or_default()
                            .extend(texts(values));
                    }
                    search.extend(texts(&node["search"]));
                }
            }
        }
        if put.is_some() {
            // Shown with the others put away, muted or not.
            node["only"] = json!({FACET: ["show"]});
        }
    }
    for node in nodes.iter_mut() {
        let Some(mark) = node.as_object_mut().and_then(|node| node.remove("awake")) else {
            continue;
        };
        match node["kind"].as_str() {
            Some("header") => node["subtitle"] = json!(overview::verdict(needs, working)),
            Some("lanes") => node["open"] = json!(overview::open_lane(needs)),
            Some("row") if mark.is_object() => project(node, &mark, away),
            Some("row") if snoozed + settled > 0 => {
                let shows = node["on"]["filter"][FACET] == json!(["show"]);
                let chats = phrase(snoozed, settled);
                node["title"] = json!(format!("{} {chats}", if shows { "Show" } else { "Hide" }));
                node["facets"] = json!(facets);
                node["search"] = json!(search);
                let when = json!({FACET: ["show"]});
                if shows {
                    node["unless"] = when;
                    node.as_object_mut().map(|node| node.remove("only"));
                } else {
                    node["only"] = when;
                }
            }
            _ => {}
        }
    }
}

/// A project's row: its agents counted again.
fn project(node: &mut Value, mark: &Value, away: &dyn Fn(&str) -> Option<Away>) {
    let (mut snoozed, mut settled) = (0, 0);
    let mut lanes = [0; 4];
    for (lane, left) in lanes.iter_mut().enumerate() {
        for key in texts(&mark["chats"][lane]) {
            match away(&key) {
                None => *left += 1,
                // Those that ended are counted only as such.
                Some(_) if lane == 3 => {}
                Some(Away::Snoozed) => snoozed += 1,
                Some(Away::Settled) => settled += 1,
            }
        }
    }
    let at = |i: usize| {
        mark["spans"][i]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
    };
    let (Some(first), Some(count)) = (at(0), at(1)) else {
        return;
    };
    let counted = if snoozed + settled > 0 && lanes[..3] == [0; 3] {
        vec![json!({"text": phrase(snoozed, settled), "faint": true})]
    } else {
        overview::project_spans(lanes)
    };
    if let Some(spans) = node["spans"].as_array_mut()
        && first + count <= spans.len()
    {
        spans.splice(first..first + count, counted);
    }
}

/// The nav entries, each `badge` without the chats put away that it counted.
pub(super) fn badges(frame: &mut Value, away: &dyn Fn(&str) -> Option<Away>) {
    for entry in frame["contributions"].as_array_mut().into_iter().flatten() {
        let Some(entry) = entry.as_object_mut() else {
            continue;
        };
        if let Some(chats) = entry.remove("badge_chats") {
            badge(entry, &chats, away);
        }
    }
}

fn badge(entry: &mut Map<String, Value>, chats: &Value, away: &dyn Fn(&str) -> Option<Away>) {
    let gone = texts(chats).filter(|key| away(key).is_some()).count() as u64;
    if let Some(badge) = entry.get("badge").and_then(Value::as_u64) {
        entry.insert("badge".into(), json!(badge.saturating_sub(gone)));
    }
}

/// `2 snoozed chats`, `1 settled chat`, `2 snoozed and 1 settled chats`.
fn phrase(snoozed: usize, settled: usize) -> String {
    let chats = if snoozed + settled == 1 {
        "chat"
    } else {
        "chats"
    };
    match (snoozed, settled) {
        (n, 0) => format!("{n} snoozed {chats}"),
        (0, n) => format!("{n} settled {chats}"),
        (a, b) => format!("{a} snoozed and {b} settled {chats}"),
    }
}

fn texts(value: &Value) -> impl Iterator<Item = String> + '_ {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| text.as_str().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(key: &str, lane: &str, project: &str) -> Value {
        json!({"kind": "agent", "lane": lane, "agent": {"conversation_key": key, "state": "idle"},
            "facets": {"project": [project], "muted": ["show"], "away": ["show"]}, "search": [key]})
    }

    fn away(key: &str) -> Option<Away> {
        match key {
            "asleep" => Some(Away::Snoozed),
            "done" => Some(Away::Settled),
            _ => None,
        }
    }

    fn page() -> Vec<Value> {
        let row = |values: Value| {
            json!({"kind": "row", "awake": true, "only": {"away": ["never"]},
                "on": {"filter": {"away": values}}})
        };
        let mut muted = card("done", "ready", "api");
        muted["agent"]["muted"] = json!(true);
        muted["only"] = json!({"muted": ["show"]});
        vec![
            json!({"kind": "header", "subtitle": "2 need you", "awake": true}),
            json!({"kind": "lanes", "open": "lane:needs", "awake": true}),
            row(json!(["show"])),
            row(json!([])),
            card("asleep", "needs", "web"),
            card("up", "working", "web"),
            muted,
        ]
    }

    fn applied(mut nodes: Vec<Value>, away: &dyn Fn(&str) -> Option<Away>) -> Vec<Value> {
        apply(&mut nodes.iter_mut().collect::<Vec<_>>(), away);
        nodes
    }

    #[test]
    fn cards_put_away_leave_the_lanes_the_counts_and_the_lane_it_opens_on() {
        let nodes = applied(page(), &away);
        assert_eq!(nodes[0]["subtitle"], "1 working");
        assert_eq!(nodes[1]["open"], "lane:working");
        assert_eq!(nodes[2]["title"], "Show 1 snoozed and 1 settled chats");
        assert_eq!(nodes[2]["unless"], json!({"away": ["show"]}));
        assert!(nodes[2]["only"].is_null());
        assert_eq!(nodes[2]["facets"]["project"], json!(["api", "web"]));
        assert_eq!(nodes[2]["search"], json!(["asleep", "done"]));
        assert_eq!(nodes[3]["title"], "Hide 1 snoozed and 1 settled chats");
        assert_eq!(nodes[3]["only"], json!({"away": ["show"]}));
        assert_eq!(nodes[4]["only"], json!({"away": ["show"]}));
        assert!(nodes[5]["only"].is_null());
        // A muted one shows with the others put away.
        assert_eq!(nodes[6]["only"], json!({"away": ["show"]}));
        // What marks the nodes stays here.
        assert!(
            nodes
                .iter()
                .all(|n| n["awake"].is_null() && n["lane"].is_null())
        );
    }

    #[test]
    fn with_none_put_away_the_page_is_the_dashboards_and_the_line_does_not_show() {
        let nodes = applied(page(), &|_| None);
        assert_eq!(nodes[0]["subtitle"], "1 needs you · 1 working");
        assert_eq!(nodes[1]["open"], "lane:needs");
        assert_eq!(nodes[2]["only"], json!({"away": ["never"]}));
        assert_eq!(nodes[3]["only"], json!({"away": ["never"]}));
        assert!(nodes[4]["only"].is_null());
        assert_eq!(nodes[6]["only"], json!({"muted": ["show"]}));
    }

    #[test]
    fn a_projects_row_and_the_badge_count_the_others() {
        let row = |chats: Value| {
            json!({"kind": "row", "spans": [{"text": "Pinned"}, {"text": "1 needs you"},
                {"text": "1 working"}, {"text": "box"}], "awake": {"spans": [1, 2], "chats": chats}})
        };
        let nodes = applied(
            vec![
                row(json!([["asleep"], ["up"], [], []])),
                row(json!([["asleep"], ["done"], [], ["gone"]])),
            ],
            &away,
        );
        let said = |node: &Value| -> Vec<String> {
            node["spans"]
                .as_array()
                .unwrap()
                .iter()
                .map(|span| span["text"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(said(&nodes[0]), ["Pinned", "1 working", "box"]);
        assert_eq!(
            said(&nodes[1]),
            ["Pinned", "1 snoozed and 1 settled chats", "box"]
        );
        let mut frame = json!({"contributions": [
            {"id": "overview", "badge": 2, "badge_chats": ["asleep", "up"]}, {"id": "notes"}]});
        badges(&mut frame, &away);
        assert_eq!(
            frame["contributions"],
            json!([{"id": "overview", "badge": 1}, {"id": "notes"}])
        );
    }
}
