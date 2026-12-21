//! Codex conversations' titles from its title index.

use super::support::*;
use std::path::Path;
use vendetta_harness::wire::TitleQuery;

/// Conversation `id`'s title, as the harness reads it from `path`.
fn conversation(path: &Path, provider: &str, id: &str) -> Option<String> {
    assert_eq!(provider, "codex");
    harness()
        .titles(&[TitleQuery {
            session_id: id.into(),
            path: Some(path.into()),
        }])
        .unwrap()
        .titles
        .remove(id)
}

both! {
    fn codex_titles_require_matching_header_and_use_exact_index_identity() {
    let dir = tempdir();
    let sessions = dir.path().join("sessions");
    std::fs::create_dir(&sessions).unwrap();
    let path = sessions.join("rollout-first.jsonl");
    std::fs::write(
        &path,
        "{\"type\":\"session_meta\",\"payload\":{\"id\":\"first\",\"cwd\":\"/work\"}}\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("session_index.jsonl"),
        "{\"id\":\"first\",\"thread_name\":\"Original name\"}\n{\"id\":\"other\",\"thread_name\":\"Other conversation\"}\n{\"id\":\"first\",\"thread_name\":\"Renamed conversation\"}\n").unwrap();
    assert_eq!(
        conversation(&path, "codex", "first").as_deref(),
        Some("Renamed conversation")
    );
    assert_eq!(conversation(&path, "codex", "other"), None);
    let other_path = sessions.join("rollout-other.jsonl");
    std::fs::write(
        &other_path,
        "{\"type\":\"session_meta\",\"payload\":{\"id\":\"other\",\"cwd\":\"/work\"}}\n",
    )
    .unwrap();
    assert_eq!(
        conversation(&other_path, "codex", "other").as_deref(),
        Some("Other conversation")
    );
    // Each read sees the index as it is now, a rewrite included, while
    // each transcript must still match its requested ID.
    std::fs::write(
        dir.path().join("session_index.jsonl"),
        "{\"id\":\"first\",\"thread_name\":\"Next refresh name\"}\n",
    )
    .unwrap();
    assert_eq!(
        conversation(&path, "codex", "first").as_deref(),
        Some("Next refresh name")
    );
    std::fs::write(
        &path,
        "{\"type\":\"session_meta\",\"payload\":{\"id\":\"other\",\"cwd\":\"/work\"}}\n",
    )
    .unwrap();
    assert_eq!(conversation(&path, "codex", "first"), None);
}

    fn a_conversation_is_titled_by_its_id_alone() {
        // A Codex whose background server holds the rollout open holds none
        // itself: its conversation is found by its id, under `CODEX_HOME`.
        let dir = tempdir();
        // SAFETY: each test runs in its own process, before any thread of it reads this.
        unsafe { std::env::set_var("CODEX_HOME", dir.path()) };
        let id = "01a29a8b-1f00-7742-b370-508cb837792f";
        let day = dir.path().join("sessions/2026/12/21");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(
            day.join(format!("rollout-2026-12-21T23-38-58-{id}.jsonl")),
            codex_header(id, Path::new("/work")),
        )
        .unwrap();
        let asked = || {
            harness()
                .titles(&[TitleQuery { session_id: id.into(), path: None }])
                .unwrap()
        };
        let untitled = asked();
        assert!(untitled.titles.is_empty());
        assert!(untitled.watch[0].ends_with("session_index.jsonl"), "{:?}", untitled.watch);
        // As Codex 0.179.0 writes it.
        std::fs::write(
            dir.path().join("session_index.jsonl"),
            format!("{}\n", serde_json::json!({"id":id,"thread_name":"Pair the Mac",
                "updated_at":"2026-12-21T21:38:58.589678Z"})),
        )
        .unwrap();
        assert_eq!(asked().titles[id], "Pair the Mac");
    }
}
