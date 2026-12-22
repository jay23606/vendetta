//! Replays `fixtures/kit/task_sections.json` (the task list's sections) and
//! `schedule_config.json` (a schedule as the editor sends it), as both apps read them.
mod common;

use vendetta_kit::{schedule_config, tasks};

#[test]
fn tasks_file_into_sections_as_both_apps_list_them() {
    let fixture = common::kit("task_sections");
    let list = fixture["tasks"].as_array().unwrap();
    let facts: Vec<tasks::Facts> = serde_json::from_value(fixture["tasks"].clone()).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let got = tasks::sections(
            &facts,
            fixture["now_ms"].as_i64().unwrap(),
            fixture["tomorrow_ms"].as_i64().unwrap(),
            case["by_project"] == true,
        );
        let mut got = serde_json::to_value(got).unwrap();
        for section in got.as_array_mut().unwrap() {
            let ids = section["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| list[i.as_u64().unwrap() as usize]["id"].clone())
                .collect();
            section["tasks"] = serde_json::Value::Array(ids);
        }
        assert_eq!(got, case["out"], "{}", case["why"]);
    }
}

#[test]
fn a_schedule_goes_as_the_editor_holds_it() {
    for case in common::kit("schedule_config").as_array().unwrap() {
        let draft: schedule_config::Draft = serde_json::from_value(case["in"].clone()).unwrap();
        assert_eq!(
            schedule_config::config(&draft),
            case["out"],
            "{}",
            case["why"]
        );
    }
}
