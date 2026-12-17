//! This person through the whole plugin, against the sandbox stand-in
//! worker with one project shared with them: a connect burst against a slow
//! worker, the shared project's group, and the people and sharing requests
//! the app no longer takes.

use super::plugin::*;
use super::sandbox::*;
use super::*;

/// What a worker busy enough that a connect burst overlaps answers slowly.
const SLOW: [&str; 5] = [
    "list_projects",
    "launch_options",
    "list_history",
    "scheduler_status",
    "project_files",
];
/// What the web client and the app ask as they connect, twice over.
const BURST: [(&str, &str); 10] = [
    ("agents", "history"),
    ("agents", "projects"),
    ("agents", "options"),
    ("agents", "project_files"),
    ("schedule", "list"),
    ("agents", "history"),
    ("agents", "projects"),
    ("agents", "options"),
    ("agents", "project_files"),
    ("schedule", "list"),
];

fn answer(method: &str) -> Option<Reply> {
    if SLOW.contains(&method) {
        // sleep-ok: the stand-in worker answers slowly, so the burst overlaps
        thread::sleep(Duration::from_millis(50));
    }
    Some(Reply::Ok(match method {
        "list_projects" => json!({"projects": []}),
        "launch_options" => json!({"default_provider": "claude", "ephemeral_after_ms": 1_800_000,
                                   "providers": []}),
        "scheduler_status" => json!({"running": true, "schedules": []}),
        "project_files" => json!({"files": []}),
        "people" => json!({"me": {"name": "qa1", "display_name": "QA", "admin": false},
                           "people": []}),
        "shares" => json!({"given": [], "received": [
            {"id": "s-1", "project": "qa-hello", "person": "test", "by": "Test", "state": "linked"}
        ]}),
        _ => return None,
    }))
}

/// A connect burst of reads, more than run at once against a slow worker,
/// all get their replies; a project another person shares is a group here
/// before it has any agent, named for its sharer and whether they answer; and people, sharing,
/// sandbox, host, share, job, and worker requests are refused.
#[test]
fn a_connect_burst_answers_and_a_shared_project_is_a_group() {
    let (plugin, _worker) = sandbox_plugin(
        Arc::new(Mutex::new(Sandbox::default())),
        |_, method, _| answer(method),
        None,
    );
    let (mut socket, _, _) = pair(&plugin.fixture);
    let mut seen = Vec::new();

    for (index, (kind, action)) in BURST.iter().enumerate() {
        write(
            &mut socket,
            json!({"type": kind, "request": format!("burst-{index}"), "action": action}),
        );
    }
    let mut replies = std::collections::HashMap::new();
    while replies.len() < BURST.len() {
        let reply = socket.until(&mut seen, "the connect burst's replies", |f| {
            [&f["request"], &f["id"]]
                .iter()
                .any(|id| id.as_str().is_some_and(|id| id.starts_with("burst-")))
        });
        let id = if reply["type"] == "error" {
            &reply["id"]
        } else {
            &reply["request"]
        };
        replies.insert(id.as_str().unwrap().to_owned(), reply);
    }
    for (id, reply) in &replies {
        assert!(
            reply["type"] != "error" && reply["ok"] == true,
            "{id}: {reply}"
        );
    }

    let group = socket.until(&mut seen, "the shared project's group", |f| {
        f["type"] == "group" && f["group"]["name"] == "qa-hello"
    });
    assert_eq!(group["group"]["shared_by"], "Test", "{group}");
    // No chat there yet: whether Test answers comes from the share.
    assert_eq!(group["group"]["shared_state"], "linked", "{group}");

    for (kind, action) in [
        ("people", "list"),
        ("sharing", "set"),
        ("projects", "list"),
        ("hosts", "list"),
        ("shares", "list"),
        ("jobs", "list"),
        ("workers", "set_icon"),
    ] {
        let request = format!("{kind}-{action}");
        write(
            &mut socket,
            json!({"type": kind, "request": request, "action": action}),
        );
        let reply = socket.until(&mut seen, "the refusal", |f| {
            f["request"] == request.as_str() || f["id"] == request.as_str()
        });
        assert!(
            reply["type"] == "error" || reply["ok"] == false,
            "{kind} {action}: {reply}"
        );
    }
}
