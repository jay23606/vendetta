//! A final reply's linked documents on a chat service: sent as files after
//! its text; its videos stay links there.
use super::*;

#[test]
fn a_reply_sends_its_linked_documents_after_its_text() {
    let (directory, harness, mut router) = fixture("idle");
    router.tick().unwrap();
    let pdf = directory.path().join("Intro-Meeting-Plan.pdf");
    fs::write(&pdf, b"%PDF-1.7 plan").unwrap();
    let fake = directory.path().join("page.pdf");
    fs::write(&fake, b"<html>").unwrap();
    let clip = directory.path().join("clip.mp4");
    fs::write(&clip, b"not read").unwrap();
    let text = format!(
        "Done: [Meeting plan]({}), [page]({}), [clip]({}), [rel](plan.pdf).",
        pdf.display(),
        fake.display(),
        clip.display()
    );
    {
        let mut h = harness.lock();
        h.takes_files = true;
        h.batches.insert(
            Some("baseline".into()),
            batch("finished", &[("final", text.as_str())], false),
        );
    }
    router.tick().unwrap();
    let h = harness.lock();
    assert_eq!(
        h.sent_files,
        [(
            "Intro-Meeting-Plan.pdf".to_owned(),
            b"%PDF-1.7 plan".to_vec(),
            "Meeting plan".to_owned()
        )]
    );
    drop(h);
    // The file that is not what its name says is told beside the reply.
    let texts = sent_texts(&harness);
    assert!(
        texts.iter().any(|text| text
            == "File page.pdf was not attached: its contents are not what its name says."),
        "{texts:?}"
    );
    assert!(!texts.iter().any(|text| text.contains("clip.mp4 was")));
    // Delivered once.
    router.tick().unwrap();
    assert_eq!(harness.lock().sent_files.len(), 1);
}

#[test]
fn without_files_a_reply_stays_text() {
    let (directory, harness, mut router) = fixture("idle");
    router.tick().unwrap();
    let pdf = directory.path().join("plan.pdf");
    fs::write(&pdf, b"%PDF-1.7 plan").unwrap();
    let text = format!("[plan]({})", pdf.display());
    harness.lock().batches.insert(
        Some("baseline".into()),
        batch("finished", &[("final", text.as_str())], false),
    );
    router.tick().unwrap();
    assert!(harness.lock().sent_files.is_empty());
}

#[test]
fn same_named_files_are_distinguished_and_same_path_is_not_repeated() {
    let (directory, harness, mut router) = fixture("idle");
    router.tick().unwrap();
    let docs_dir = directory.path().join("docs");
    let building_dir = directory
        .path()
        .join("website/docs/src/content/docs/building");
    fs::create_dir_all(&docs_dir).unwrap();
    fs::create_dir_all(&building_dir).unwrap();
    let first = docs_dir.join("protocol.md");
    let second = building_dir.join("protocol.md");
    fs::write(&first, [0u8, 1, 2]).unwrap();
    fs::write(&second, [0u8, 1, 2]).unwrap();
    let missing_dot = directory.path().join(".").join("missing.pdf");
    let missing = directory.path().join("missing.pdf");
    let text = format!(
        "See [docs](file://{}) and [building](file://{}); also [a]({}) and [b]({}).",
        first.display(),
        second.display(),
        missing_dot.display(),
        missing.display(),
    );
    {
        let mut h = harness.lock();
        h.takes_files = true;
        h.batches.insert(
            Some("baseline".into()),
            batch("finished", &[("final", text.as_str())], false),
        );
    }
    router.tick().unwrap();
    let texts = sent_texts(&harness);
    let notes = texts
        .iter()
        .find(|text| text.contains("was not attached"))
        .unwrap_or_else(|| panic!("expected refusal notes in {texts:?}"));
    assert!(
        notes.contains(
            "File docs/protocol.md was not attached: its contents are not what its name says."
        ),
        "{notes}"
    );
    assert!(
        notes.contains(
            "File building/protocol.md was not attached: its contents are not what its name says."
        ),
        "{notes}"
    );
    assert_eq!(
        notes.matches("missing.pdf was not attached").count(),
        1,
        "{notes}"
    );
}

#[test]
fn a_reply_from_another_machine_attaches_its_linked_documents() {
    for place in ["worker", "coordinator"] {
        let (_directory, harness, mut router) = fixture("idle");
        {
            let mut h = harness.lock();
            h.takes_files = true;
            h.linked_file_limit = Some(512 * 1024);
            match place {
                "worker" => {
                    h.agents[0]["worker"] = json!({"id": "57d7de7dc0f986f4", "name": "mac"});
                }
                "coordinator" => h.away_from_worker = true,
                _ => {}
            }
        }
        router.tick().unwrap();
        let first_path = "/remote/wt/docs/protocol.md";
        let second_path = "/remote/wt/website/docs/src/content/docs/building/protocol.md";
        let big_path = "/remote/wt/huge.pdf";
        let missing_path = "/remote/wt/missing.pdf";
        let missing_dot = "/remote/wt/./missing.pdf";
        let first_bytes = "# Protocol A\n".repeat(20_000).into_bytes();
        let second_bytes = "# Protocol B\n".repeat(21_000).into_bytes();
        let mut big_bytes = b"%PDF-1.7\n".to_vec();
        big_bytes.resize(600 * 1024, b'a');
        let text = format!(
            "Read [docs](file://{first_path}) and [building](file://{second_path}), \
             skip [huge]({big_path}), and [gone1]({missing_path}) / [gone2]({missing_dot})."
        );
        {
            let mut h = harness.lock();
            h.remote_files
                .insert(first_path.into(), first_bytes.clone());
            h.remote_files
                .insert(second_path.into(), second_bytes.clone());
            h.remote_files.insert(big_path.into(), big_bytes);
            h.batches.insert(
                Some("baseline".into()),
                batch("finished", &[("final", text.as_str())], false),
            );
        }
        router.tick().unwrap();
        let h = harness.lock();
        assert_eq!(
            h.sent_files,
            [
                ("protocol.md".to_owned(), first_bytes, "docs".to_owned()),
                (
                    "protocol.md".to_owned(),
                    second_bytes,
                    "building".to_owned()
                ),
            ],
            "{place}"
        );
        let calls = h
            .calls
            .iter()
            .filter(|(name, _)| name == "read_agent_file")
            .count();
        assert!(calls >= 4, "{place}: {calls}");
        drop(h);
        let texts = sent_texts(&harness);
        let notes = texts
            .iter()
            .find(|text| text.contains("was not attached"))
            .unwrap_or_else(|| panic!("{place}: expected refusal notes in {texts:?}"));
        assert!(
            notes.contains("File huge.pdf was not attached: larger than this chat service takes."),
            "{place}: {notes}"
        );
        assert_eq!(
            notes
                .matches("File missing.pdf was not attached: the file could not be read.")
                .count(),
            1,
            "{place}: {notes}"
        );
        // Decided once: a second tick neither re-fetches nor re-sends.
        let before_calls = harness.lock().calls.len();
        router.tick().unwrap();
        assert_eq!(harness.lock().sent_files.len(), 2, "{place}");
        assert_eq!(
            harness.lock().calls[before_calls..]
                .iter()
                .filter(|(name, _)| name == "read_agent_file")
                .count(),
            0,
            "{place}"
        );
    }
}

#[test]
fn a_remote_multi_piece_document_attaches_whole() {
    let (_directory, harness, mut router) = fixture("idle");
    let limit = vendetta_media::file::MAX_FILE_BYTES;
    {
        let mut h = harness.lock();
        h.takes_files = true;
        h.away_from_worker = true;
        h.linked_file_limit = Some(limit);
    }
    router.tick().unwrap();
    let path = "/remote/wt/large.md";
    let bytes = vec![b'a'; vendetta_protocol::rpc::people::MAX_STAGED_PIECE + 1000];
    let text = format!("[large](file://{path})");
    {
        let mut h = harness.lock();
        h.remote_files.insert(path.into(), bytes.clone());
        h.batches.insert(
            Some("baseline".into()),
            batch("finished", &[("final", text.as_str())], false),
        );
    }
    router.tick().unwrap();
    let h = harness.lock();
    assert_eq!(
        h.sent_files,
        [("large.md".to_owned(), bytes, "large".to_owned())]
    );
    assert_eq!(
        h.calls
            .iter()
            .filter(|(name, _)| name == "read_agent_file")
            .count(),
        2
    );
}

#[test]
fn distinct_names_tell_same_named_paths_apart() {
    assert_eq!(
        distinct_names(&[
            Path::new("/a/docs/protocol.md"),
            Path::new("/b/docs/protocol.md"),
            Path::new("/c/building/protocol.md"),
            Path::new("/d/unique.pdf"),
        ]),
        [
            "a/docs/protocol.md",
            "b/docs/protocol.md",
            "building/protocol.md",
            "unique.pdf",
        ]
    );
    assert_eq!(
        distinct_names(&[
            Path::new("/docs/protocol.md"),
            Path::new("/x/docs/protocol.md"),
        ]),
        ["/docs/protocol.md", "x/docs/protocol.md"]
    );
}
