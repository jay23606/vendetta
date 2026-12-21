//! Tests for the shared tools library store and skill delivery.

use super::*;

fn skill(text: &str) -> Vec<File> {
    vec![File {
        path: "SKILL.md".into(),
        mode: files::PLAIN,
        bytes: format!("---\nname: x\ndescription: {text}\n---\n").into_bytes(),
    }]
}

fn put(name: &str, mode: Put, source: Option<&str>, live: Option<&str>) -> PutSkill {
    PutSkill {
        name: name.into(),
        mode,
        description: String::new(),
        source: source.map(str::to_owned),
        git_ref: None,
        commit: Some("c".repeat(40)),
        live_path: live.map(str::to_owned),
        hash: None,
    }
}

#[test]
fn the_built_ins_are_always_listed_and_never_changed() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::open(dir.path()).unwrap();
    let names: Vec<_> = service.view().skills.into_iter().map(|s| s.name).collect();
    assert_eq!(
        names,
        [
            "vendetta",
            "vendetta-teams",
            "vendetta-alerts",
            "vendetta-pages"
        ]
    );
    assert!(
        service
            .manifest()
            .skills
            .iter()
            .all(|s| service.store.has(&s.hash))
    );
    let error = service
        .put_skill("w", &put("vendetta", Put::Install, None, None), &skill("a"))
        .unwrap_err();
    assert!(error.to_string().contains("built in"), "{error}");
    assert!(service.remove_skill("vendetta").is_err());
}

#[test]
fn a_skill_installs_updates_from_its_source_and_removes_with_its_copy() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::open(dir.path()).unwrap();
    let first = service
        .put_skill(
            "w",
            &put("pass", Put::Install, Some("o/r/pass"), None),
            &skill("one"),
        )
        .unwrap();
    assert!(service.store.has(&first.hash));
    let again = service.put_skill(
        "w",
        &put("pass", Put::Install, Some("o/r/pass"), None),
        &skill("one"),
    );
    assert!(again.unwrap_err().to_string().contains("already"));
    assert!(
        service
            .put_skill(
                "w",
                &put("pass", Put::Update, Some("o/other/pass"), None),
                &skill("two")
            )
            .is_err()
    );
    let second = service
        .put_skill(
            "w",
            &put("pass", Put::Update, Some("o/r/pass"), None),
            &skill("two"),
        )
        .unwrap();
    assert_ne!(first.hash, second.hash);
    assert!(!service.store.has(&first.hash), "an old copy goes");
    let revision = service.manifest().revision;
    service.remove_skill("pass").unwrap();
    assert!(!service.store.has(&second.hash));
    assert!(service.manifest().revision > revision);
    // Kept across a restart.
    service
        .put_skill(
            "w",
            &put("kept", Put::Install, Some("o/r/k"), None),
            &skill("k"),
        )
        .unwrap();
    let reopened = Service::open(dir.path()).unwrap();
    assert!(reopened.view().skills.iter().any(|s| s.name == "kept"));
}

#[test]
fn a_live_skill_is_changed_only_by_the_worker_that_holds_it() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::open(dir.path()).unwrap();
    service
        .put_skill(
            "laptop",
            &put("mine", Put::Install, None, Some("/home/me/mine")),
            &skill("a"),
        )
        .unwrap();
    assert!(service.put_live("desktop", "mine", &skill("b")).is_err());
    service.put_live("laptop", "mine", &skill("b")).unwrap();
    assert!(service.put_live("laptop", "vendetta", &skill("b")).is_err());
    let hash = service
        .view()
        .skills
        .iter()
        .find(|s| s.name == "mine")
        .unwrap()
        .hash
        .clone();
    assert_eq!(files::hash(&service.files(&hash).unwrap()), hash);
}

#[test]
fn a_mismatched_hash_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::open(dir.path()).unwrap();
    let mut request = put("pass", Put::Install, Some("o/r"), None);
    request.hash = Some("sha256:".to_owned() + &"0".repeat(64));
    assert!(service.put_skill("w", &request, &skill("one")).is_err());
}
