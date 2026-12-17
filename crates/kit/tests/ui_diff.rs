//! Replays `fixtures/kit/ui_diff.json`: a plugin page's hunks, file tree,
//! and marks as both apps draw and pick them.
mod common;

use vendetta_kit::ui::diff;

#[test]
fn diffs_read_and_pick_as_both_apps_do() {
    for case in common::kit("ui_diff").as_array().unwrap() {
        let name = case["read"].as_str().unwrap();
        let got = diff::by_name(name, &case["in"]).unwrap_or_else(|| panic!("no reader {name}"));
        assert_eq!(got, case["out"], "{name}: {}", case["why"]);
    }
}
