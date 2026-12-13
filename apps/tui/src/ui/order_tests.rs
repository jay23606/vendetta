//! The steady order and pinning: a project's agents pinned, declared, live,
//! exited, each in the manual order; projects pinned, then the newest.
use super::flow_tests::Flow;
use super::tests::{archived, rendered, row_of, team_fixture, tracked_panes, tree};
use super::*;
use crate::terminal::tests::panes;
use serde_json::json;

/// One project of five single-pane tabs, agents A–E (pids 501–505, created
/// 1–5), and an exited conversation; C and A in the manual order, in that
/// order; D declared.
fn steady_fixture(layout: crate::chooser_layout::Layout) -> App {
    let mut app = App::new(Config {
        view: View::All,
        icons: vendetta_ui_common::icons::Icons::Text,
        layout,
        ..Config::default()
    });
    assert!(app.config.sort == Sort::Steady, "the default sort");
    app.icons = IconSet::detect(vendetta_ui_common::icons::Icons::Text);
    app.server = "/tmp/vendetta-test,100,1000".into();
    let base = tracked_panes().remove(0);
    let mut listed = Vec::new();
    for (index, title) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
        let pid = 501 + index as u32;
        let mut pane = base.clone();
        pane.window = format!("@{index}");
        pane.window_index = index as u32;
        pane.window_name = format!("tab {index}");
        pane.window_active = index == 0;
        pane.id = format!("%{pid}");
        pane.pid = pid;
        pane.agents[0].pid = pid;
        pane.agents[0].title = title.into();
        pane.agents[0].state = State::Idle;
        app.panes.push(pane);
        let mut value = json!({"provider": "codex", "pid": pid, "title": title,
            "conversation_key": format!("k-{pid}"), "created_ms": index + 1});
        if title == "D" {
            value["declared"] = json!({"folder": "/tmp/project", "id": "d"});
        }
        listed.push(value);
    }
    let mut exited = archived(&panes()[0]);
    exited.title = "Old".into();
    exited.tab = "9: old".into();
    app.history.push(exited);
    app.teams = Teams::listed(&listed, &[]);
    app.teams.order.manual = vec!["k-503".into(), "k-501".into()];
    app.teams.order.agents = vec!["k-505".into()];
    app.rebuild();
    app
}

/// The titles of the project's rows beneath its header, in order.
fn agent_titles(app: &App) -> Vec<String> {
    let header = app
        .rows
        .iter()
        .position(|row| row.kind == Kind::Session && row.label == "project")
        .expect("the project's header");
    app.rows[header + 1..]
        .iter()
        .take_while(|row| row.kind != Kind::Session)
        .map(|row| {
            if row.archive.is_some() {
                "exited".to_owned()
            } else {
                row_agents(row, &app.panes, &app.unplaced)
                    .map(|agent| agent.title.clone())
                    .collect()
            }
        })
        .collect()
}

#[test]
fn a_projects_agents_list_pinned_declared_live_exited_each_in_the_manual_order() {
    for layout in [
        crate::chooser_layout::Layout::tree(),
        crate::chooser_layout::Layout::default(),
    ] {
        let mut app = steady_fixture(layout);
        if app.projects_view() {
            app.selected = row_of(&app, "project");
            app.branch(true);
        }
        // Live: B, which the manual order does not hold, first; then C, A.
        assert_eq!(agent_titles(&app), ["E", "D", "B", "C", "A", "exited"]);
        // Nothing an agent does moves it: a reply, a state, activity.
        for pane in &mut app.panes {
            pane.activity += 100;
        }
        app.panes[0].agents[0].state = State::Running;
        app.panes[0].agents[0].updated_ms = 9_999;
        app.panes[1].agents[0].state = State::Approval;
        app.rebuild();
        assert_eq!(agent_titles(&app), ["E", "D", "B", "C", "A", "exited"]);
        // Unpinned, E is live and newest of the unordered ones.
        app.teams.order.agents.clear();
        app.rebuild();
        assert_eq!(agent_titles(&app), ["D", "E", "B", "C", "A", "exited"]);
        // Pinned while exited, a conversation stays in the pinned group.
        let exited = app.conversation(&app.history[0]);
        app.teams.order.agents = vec![exited];
        app.rebuild();
        assert_eq!(agent_titles(&app), ["exited", "D", "E", "B", "C", "A"]);
    }
}

#[test]
fn pinning_lifts_a_member_only_among_its_teams() {
    let mut app = team_fixture();
    // Fix A, the member in Lead's project, is listed beneath Lead.
    let lead = row_of(&app, "Lead");
    let member = row_of(&app, "Fix A");
    assert_eq!(app.rows[member].parent.as_ref(), Some(&app.rows[lead].key));
    app.teams.order.agents = vec!["k-201".into()];
    app.rebuild();
    let lead = row_of(&app, "Lead");
    let member = row_of(&app, "Fix A");
    assert_eq!(member, lead + 1);
    assert_eq!(app.rows[member].parent.as_ref(), Some(&app.rows[lead].key));
}

#[test]
fn projects_list_master_chats_pinned_then_the_newest() {
    let mut app = App::new(Config {
        view: View::All,
        expand: Expand::Sessions,
        ..tree()
    });
    let mut fixture = tracked_panes();
    let mut listed = Vec::new();
    for (i, name) in ["alpha", "beta", "gamma"].into_iter().enumerate() {
        fixture[i].session = format!("${i}");
        fixture[i].session_name = name.into();
        fixture[i].window = format!("@{i}");
        // Activity no longer orders them.
        fixture[i].activity = 10 - i as u64;
        let pid = fixture[i].pid;
        listed.push(json!({"provider": "codex", "pid": pid,
            "conversation_key": format!("k-{pid}"), "created_ms": 100 * (i + 1)}));
    }
    app.panes = fixture;
    app.teams = Teams::listed(&listed, &[]);
    app.rebuild();
    let headers = |app: &App| -> Vec<String> {
        app.rows
            .iter()
            .filter(|row| row.kind == Kind::Session)
            .map(|row| row.label.clone())
            .collect()
    };
    // The newest created first.
    assert_eq!(headers(&app), ["gamma", "beta", "alpha"]);
    app.teams.order.projects = vec!["alpha".into(), "beta".into()];
    app.rebuild();
    assert_eq!(headers(&app), ["alpha", "beta", "gamma"]);
    // A pin's mark shows on the project's row.
    let pin = app.icons.get(Icon::Pinned).to_owned();
    let screen = rendered(&mut app, 120, 30);
    let line = |name: &str| {
        screen
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("no {name} in {screen}"))
            .to_owned()
    };
    assert!(line("alpha").contains(&pin), "{screen}");
    assert!(!line("gamma").contains(&pin), "{screen}");
    // Unpinned, a project returns to its place.
    app.teams.order.projects = vec!["beta".into()];
    app.rebuild();
    assert_eq!(headers(&app), ["beta", "gamma", "alpha"]);
}

#[test]
fn o_cycles_steady_activity_name_status_and_back() {
    let flow = Flow::new();
    let mut app = App::new(tree());
    let mut seen = vec![];
    for _ in 0..4 {
        flow.key(&mut app, KeyCode::Char('O'));
        seen.push(match app.config.sort {
            Sort::Steady => "steady",
            Sort::Activity => "activity",
            Sort::Name => "name",
            Sort::Status => "status",
        });
    }
    assert_eq!(seen, ["activity", "name", "status", "steady"]);
}

/// Waits for the pin in flight to come back.
fn settle_pin(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.pinning.is_some() {
        assert!(std::time::Instant::now() < deadline, "{}", app.error);
        app.poll_pin();
        std::thread::yield_now();
    }
}

#[test]
fn star_pins_and_unpins_the_selected_agent_and_project_through_the_worker() {
    let flow = Flow::new();
    let mut app = team_fixture();
    let pin = app.icons.get(Icon::Pinned).to_owned();
    // An agent: pinned, its mark shown.
    flow.worker
        .reply("set_pin", json!({"agents": ["k-202"], "projects": []}));
    app.selected = row_of(&app, "Fix B");
    flow.key(&mut app, KeyCode::Char('*'));
    settle_pin(&mut app);
    assert!(app.error.is_empty(), "{}", app.error);
    assert_eq!(
        flow.worker.calls_of("set_pin"),
        vec![json!({"agent": "k-202", "pinned": true})]
    );
    assert_eq!(app.notice, "Pinned Fix B.");
    let screen = rendered(&mut app, 120, 30);
    let line = |screen: &str, name: &str| {
        screen
            .lines()
            .find(|line| line.contains(name))
            .unwrap_or_else(|| panic!("no {name} in {screen}"))
            .to_owned()
    };
    assert!(line(&screen, "0: Fix B").contains(&pin), "{screen}");
    assert!(!line(&screen, "[Manager] Lead").contains(&pin), "{screen}");
    // Again: unpinned.
    flow.worker
        .reply("set_pin", json!({"agents": [], "projects": []}));
    app.selected = row_of(&app, "Fix B");
    flow.key(&mut app, KeyCode::Char('*'));
    settle_pin(&mut app);
    assert_eq!(
        flow.worker.calls_of("set_pin")[1],
        json!({"agent": "k-202", "pinned": false})
    );
    assert!(app.teams.order.agents.is_empty());
    // A project, by its name.
    flow.worker
        .reply("set_pin", json!({"agents": [], "projects": ["other"]}));
    app.selected = app
        .rows
        .iter()
        .position(|row| row.kind == Kind::Session && row.label == "other")
        .unwrap();
    flow.key(&mut app, KeyCode::Char('*'));
    settle_pin(&mut app);
    assert_eq!(
        flow.worker.calls_of("set_pin")[2],
        json!({"project": "other", "pinned": true})
    );
    assert_eq!(app.teams.order.projects, ["other"]);
    // The worker's refusal is said; nothing changes.
    flow.worker
        .answer("set_pin", |_| Err("too many pins".into()));
    app.selected = row_of(&app, "Lead");
    flow.key(&mut app, KeyCode::Char('*'));
    settle_pin(&mut app);
    assert!(app.error.contains("too many pins"), "{}", app.error);
    assert_eq!(app.teams.order.projects, ["other"]);
}

#[test]
fn star_on_the_master_or_chats_says_they_are_always_first() {
    let flow = Flow::new();
    let mut app = App::new(tree());
    app.panes = tracked_panes();
    app.panes[0].session_name = vendetta_protocol::CHATS.into();
    app.rebuild();
    app.selected = app
        .rows
        .iter()
        .position(|row| row.kind == Kind::Session && row.label == vendetta_protocol::CHATS)
        .unwrap();
    flow.key(&mut app, KeyCode::Char('*'));
    assert!(app.error.contains("always first"), "{}", app.error);
    assert!(app.pinning.is_none());
    assert!(flow.worker.calls_of("set_pin").is_empty());
}
