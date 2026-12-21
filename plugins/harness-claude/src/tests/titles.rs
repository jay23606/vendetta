//! Claude conversations' titles from the records Claude 2.1.354 appends to
//! their transcripts, found by id alone: a running Claude holds none open.

use super::support::*;
use std::{fs, path::Path};
use vendetta_harness::wire::{TitleQuery, Titles};

/// The transcript of [`CLAUDE_ID`] as Claude keeps it, under a config folder
/// of this test's own, holding `records` after its root.
fn transcript(config: &Path, records: &[String]) -> std::path::PathBuf {
    // SAFETY: each test runs in its own process, before any thread of it reads this.
    unsafe { std::env::set_var("CLAUDE_CONFIG_DIR", config) };
    let project = config.join("projects/-home-me-app");
    fs::create_dir_all(&project).unwrap();
    let path = project.join(format!("{CLAUDE_ID}.jsonl"));
    let root = claude_root(config);
    fs::write(&path, format!("{root}\n{}\n", records.join("\n"))).unwrap();
    fs::canonicalize(path).unwrap()
}

/// A record of `kind` as Claude writes it, its type first.
fn record(kind: &str, field: &str, title: &str, id: &str) -> String {
    format!(r#"{{"type":"{kind}","{field}":"{title}","sessionId":"{id}"}}"#)
}

fn ai(title: &str) -> String {
    record("ai-title", "aiTitle", title, CLAUDE_ID)
}

fn custom(title: &str) -> String {
    record("custom-title", "customTitle", title, CLAUDE_ID)
}

/// What the worker's query about [`CLAUDE_ID`], by its id alone, answers.
fn asked() -> Titles {
    harness()
        .titles(&[TitleQuery {
            session_id: CLAUDE_ID.into(),
            path: None,
        }])
        .unwrap()
}

fn title() -> Option<String> {
    asked().titles.remove(CLAUDE_ID)
}

both! {
    fn the_last_title_is_read_and_a_given_one_wins() {
        let dir = tempdir();
        let path = transcript(dir.path(), &[]);
        assert_eq!(asked(), Titles { titles: Default::default(), watch: vec![path.clone()] });
        transcript(dir.path(), &[ai("First guess"), ai("Pair the Mac")]);
        assert_eq!(title().as_deref(), Some("Pair the Mac"));
        assert_eq!(asked().watch, [path]);
        transcript(dir.path(), &[custom("My name"), ai("Pair the Mac")]);
        assert_eq!(title().as_deref(), Some("My name"));
        for records in [
            [custom("Mine"), custom(" "), ai("Pair the Mac")],
            [custom("Mine"), ai("Pair the Mac"), custom("")],
        ] {
            transcript(dir.path(), &records);
            assert_eq!(title().as_deref(), Some("Pair the Mac"), "{records:?}");
        }
        transcript(dir.path(), &[custom("Mine"), custom("")]);
        assert_eq!(title(), None);
        transcript(dir.path(), &[custom(""), custom("Mine"), ai("Pair the Mac")]);
        assert_eq!(title().as_deref(), Some("Mine"));
    }

    fn only_this_conversations_title_records_count() {
        let dir = tempdir();
        let other = record("ai-title", "aiTitle", "Another conversation", "11111111-1111-4111-8111-111111111111");
        let quoted = claude_record(dir.path(), "reply", "assistant", "end_turn",
            serde_json::json!([{"type": "text", "text": ai("Quoted")}])).to_string();
        transcript(dir.path(), &[ai("Pair the Mac"), other, quoted]);
        assert_eq!(title().as_deref(), Some("Pair the Mac"));
    }

    fn a_title_is_looked_for_near_the_end_only() {
        let dir = tempdir();
        let filler = |bytes: usize| claude_record(dir.path(), "reply", "assistant", "end_turn",
            serde_json::json!([{"type": "text", "text": "x".repeat(bytes)}])).to_string();
        transcript(dir.path(), &[ai("Pair the Mac"), filler(1024 * 1024)]);
        assert_eq!(title().as_deref(), Some("Pair the Mac"), "behind a long record");
        transcript(dir.path(), &[ai("Pair the Mac"), filler(3 * 1024 * 1024)]);
        assert_eq!(title(), None, "never the whole transcript");
    }

    // Claude 2.1.354 writes a given name again right before each title of its
    // own. Wherever the part read begins, in the name or right after it, the
    // title behind it never stands for it.
    fn a_given_name_the_part_read_cuts_off_never_loses_to_claudes_title() {
        let dir = tempdir();
        let filler = |bytes: usize| claude_record(dir.path(), "reply", "assistant", "end_turn",
            serde_json::json!([{"type": "text", "text": "x".repeat(bytes)}])).to_string();
        // The file's end is `tail` bytes past `into` bytes of the name's line.
        let cut = |tail: usize, into: usize| {
            let after = tail + into - (custom("Mine").len() + 1) - (ai("Pair the Mac").len() + 1);
            let last = filler(after - 1 - filler(0).len());
            assert_eq!(last.len() + 1, after);
            transcript(dir.path(), &[filler(0), custom("Mine"), ai("Pair the Mac"), last]);
        };
        for into in [0, 1, 40, custom("Mine").len(), custom("Mine").len() + 1] {
            cut(256 * 1024, into);
            assert_eq!(title().as_deref(), Some("Mine"), "{into} bytes into the name");
            cut(2 * 1024 * 1024, into);
            // Nothing further back is read: no title, never the wrong one.
            assert_ne!(title().as_deref(), Some("Pair the Mac"), "{into} bytes into the name");
        }
    }

    fn a_conversation_with_no_transcript_yet_names_nothing_to_watch() {
        let dir = tempdir();
        let path = transcript(dir.path(), &[]);
        fs::remove_file(&path).unwrap();
        assert_eq!(asked(), Titles::default());
        transcript(dir.path(), &[ai("Pair the Mac")]);
        assert_eq!(title().as_deref(), Some("Pair the Mac"));
    }
}
