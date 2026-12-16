//! Replays `fixtures/kit/ui_read.json`: what both apps draw of plugin UI's
//! clicks, contributions, asks, actions, controls, and figures, as iOS read them.
mod common;

use vendetta_kit::ui::read;

#[test]
fn plugin_ui_reads_as_on_ios() {
    for case in common::kit("ui_read").as_array().unwrap() {
        let name = case["read"].as_str().unwrap();
        let got = read::by_name(name, &case["in"]).unwrap_or_else(|| panic!("no reader {name}"));
        assert_eq!(got, case["out"], "{name}: {}", case["why"]);
    }
}

#[test]
fn a_page_lays_out_once_for_a_filter_and_a_width() {
    use vendetta_kit::ui::{Filter, Page, layout};
    for case in common::kit("ui_layout").as_array().unwrap() {
        let page: Page = serde_json::from_value(case["page"].clone()).unwrap();
        let filter: Filter = serde_json::from_value(case["filter"].clone()).unwrap();
        let got = layout::layout(
            &page,
            &filter,
            case["wide"] == true,
            case["own_back"] == true,
        );
        assert_eq!(
            serde_json::to_value(got).unwrap(),
            case["out"],
            "{}",
            case["why"]
        );
    }
}

#[test]
fn nodes_are_read_once_for_drawing() {
    let case = common::kit("ui_read_nodes");
    let got: serde_json::Value = serde_json::from_str(&vendetta_kit::ui::layout::read_nodes_json(
        &case["in"].to_string(),
    ))
    .unwrap();
    assert_eq!(got, case["out"], "{}", case["why"]);
}
