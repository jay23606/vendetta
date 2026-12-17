//! Replays `fixtures/kit/page_links.json`: the page a link names, a page's
//! title, what `open` answers, and a page's pin, as both apps read them.
mod common;

use vendetta_kit::page_links;

#[test]
fn pages_are_named_titled_opened_and_pinned_as_both_apps_do() {
    for case in common::kit("page_links").as_array().unwrap() {
        let name = case["read"].as_str().unwrap();
        let got =
            page_links::by_name(name, &case["in"]).unwrap_or_else(|| panic!("no reader {name}"));
        assert_eq!(got, case["out"], "{name}: {}", case["why"]);
    }
}
