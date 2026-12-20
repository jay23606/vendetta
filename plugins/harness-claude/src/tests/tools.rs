//! The central tools in Claude, over a temporary config folder.

use super::*;
use crate::tools::{Paths, import, register};
use vendetta_harness::{
    conformance::{ToolsExpect, tools},
    wire::{ImportRequest, ImportState, Imported, RegisterRequest},
};

/// Claude, its tools calls answered in a temporary folder.
struct InTemp(Paths);

impl Plugin for InTemp {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn declaration(&self) -> vendetta_protocol::Declaration {
        Claude.declaration()
    }
    fn tools_register(
        &self,
        request: &RegisterRequest,
    ) -> Result<vendetta_harness::wire::Registered> {
        register(&self.0, request)
    }
    fn tools_import(&self, request: &ImportRequest) -> Result<Imported> {
        import(&self.0, request)
    }
}

fn paths(directory: &Path) -> Paths {
    Paths {
        config: directory.join("claude"),
        state: directory.join("claude.json"),
        claude: directory.join("no-claude"),
    }
}

/// A `claude` that drops the named server from the state file, as Claude does.
const STUB_REMOVES: &str = "python3 -c 'import json,sys;p=sys.argv[1];d=json.load(open(p));d[\"mcpServers\"].pop(sys.argv[2]);json.dump(d,open(p,\"w\"),indent=2)' \"$STATE\" \"$6\"";

/// A `claude` script that checks its arguments and then runs `body`.
fn stub(directory: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = directory.join("stub-claude");
    fs::write(
        &path,
        format!(
            "#!/bin/sh\n[ \"$1 $2 $3 $4 $5\" = \"mcp remove -s user --\" ] || exit 2\nSTATE={}\n{body}\n",
            directory.join("claude.json").display()
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

const SETTINGS: &str = "{\n    // the owner's\n    \"model\": \"opus\",\n    \"env\": {\n        \"A\": \"1\",\n        \"CLAUDE_CODE_PLUGIN_DIRS\": \"/mine/plugin\"\n    },\n    \"hooks\": {}\n}\n";

const STATE: &str = "{\n  \"numStartups\": 7,\n  \"mcpServers\": {\n    \"brave\": {\"type\": \"http\", \"url\": \"https://b.example/mcp\"},\n    \"plane\": {\"type\": \"http\", \"url\": \"https://p.example/mcp\", \"headers\": {\"Authorization\": \"Bearer sk-abc\"}},\n    \"fs\": {\"type\": \"stdio\", \"command\": \"node\", \"args\": [\"fs.js\"]},\n    \"wrapped\": {\"type\": \"stdio\", \"command\": \"npx\", \"args\": [\"-y\", \"mcp-remote\", \"https://w.example/mcp\"]}\n  },\n  \"projects\": {}\n}\n";

fn seed(directory: &Path) -> Paths {
    let mut paths = paths(directory);
    paths.claude = stub(directory, STUB_REMOVES);
    fs::create_dir_all(paths.config.join("skills/proton-pass")).unwrap();
    fs::write(
        paths.config.join("skills/proton-pass/SKILL.md"),
        "---\nname: proton-pass\ndescription: Passwords\n---\nbody\n",
    )
    .unwrap();
    // The Mod's folder is Vendetta's.
    fs::create_dir_all(paths.config.join("skills/vendetta")).unwrap();
    fs::write(
        paths.config.join("skills/vendetta/SKILL.md"),
        "---\nname: vendetta\n---\n",
    )
    .unwrap();
    fs::write(paths.config.join("settings.json"), SETTINGS).unwrap();
    fs::write(&paths.state, STATE).unwrap();
    paths
}

#[test]
fn it_satisfies_the_tools_calls() {
    let directory = tempfile::tempdir().unwrap();
    let paths = seed(directory.path());
    let folder = directory.path().join("state/tools/host/shared");
    fs::create_dir_all(&folder).unwrap();
    tools(
        Box::leak(Box::new(InTemp(paths))),
        &folder,
        &ToolsExpect {
            skills: &["proton-pass"],
            importable: &["brave", "wrapped"],
            blocked: &["plane"],
            not_importable: &["fs"],
        },
    );
}

#[test]
fn a_registration_adds_one_entry_and_removal_takes_out_that_one() {
    let directory = tempfile::tempdir().unwrap();
    let paths = seed(directory.path());
    let folder = directory.path().join("state/tools/host/shared");
    fs::create_dir_all(&folder).unwrap();
    let request = |gone| RegisterRequest {
        target: "host".into(),
        dir: folder.clone(),
        gone,
    };
    register(&paths, &request(false)).unwrap();
    let text = fs::read_to_string(paths.config.join("settings.json")).unwrap();
    assert!(text.contains("// the owner's") && text.contains("\"A\": \"1\""));
    let value: serde_json::Value =
        serde_json::from_str(&text.replace("// the owner's", "")).unwrap();
    assert_eq!(
        value["env"]["CLAUDE_CODE_PLUGIN_DIRS"],
        format!("/mine/plugin:{}", folder.display())
    );
    // The owner's own skill of a name the folder holds is reported, never replaced.
    fs::create_dir_all(folder.join("skills/proton-pass")).unwrap();
    fs::write(folder.join("skills/proton-pass/SKILL.md"), "---\n---\n").unwrap();
    fs::create_dir_all(folder.join("skills/other")).unwrap();
    fs::write(folder.join("skills/other/SKILL.md"), "---\n---\n").unwrap();
    let done = register(&paths, &request(false)).unwrap();
    assert_eq!(
        done.clashes
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["proton-pass"]
    );
    assert!(register(&paths, &request(true)).unwrap().clashes.is_empty());
    register(&paths, &request(false)).unwrap();
    // The same again changes nothing.
    register(&paths, &request(false)).unwrap();
    assert_eq!(
        fs::read_to_string(paths.config.join("settings.json")).unwrap(),
        text
    );
    // Gone: the owner's own plugin folder stays, and so does the rest of the file.
    register(&paths, &request(true)).unwrap();
    assert_eq!(
        fs::read_to_string(paths.config.join("settings.json")).unwrap(),
        SETTINGS
    );
}

#[test]
fn the_last_registration_leaves_no_empty_variable_and_a_missing_folder_is_dropped() {
    let directory = tempfile::tempdir().unwrap();
    let paths = paths(directory.path());
    fs::create_dir_all(&paths.config).unwrap();
    fs::write(
        paths.config.join("settings.json"),
        "{\"env\": {\"A\": \"1\"}}",
    )
    .unwrap();
    let old = directory.path().join("old/tools/host/shared");
    let new = directory.path().join("new/tools/host/shared");
    fs::create_dir_all(&new).unwrap();
    // An earlier registration whose folder is gone goes with the next one.
    fs::write(
        paths.config.join("settings.json"),
        format!(
            "{{\"env\": {{\"CLAUDE_CODE_PLUGIN_DIRS\": \"{}\"}}}}",
            old.display()
        ),
    )
    .unwrap();
    let call = |dir: &Path, gone| {
        register(
            &paths,
            &RegisterRequest {
                target: "host".into(),
                dir: dir.into(),
                gone,
            },
        )
        .unwrap();
        fs::read_to_string(paths.config.join("settings.json")).unwrap()
    };
    assert!(call(&new, false).contains(&new.display().to_string()));
    assert!(
        !fs::read_to_string(paths.config.join("settings.json"))
            .unwrap()
            .contains("old/")
    );
    assert!(!call(&new, true).contains("CLAUDE_CODE_PLUGIN_DIRS"));
}

#[test]
fn an_import_removes_what_was_confirmed_and_keeps_the_rest_of_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let paths = seed(directory.path());
    let Imported::List(list) = import(&paths, &ImportRequest::List).unwrap() else {
        panic!("a list")
    };
    let state = |name: &str| list.servers.iter().find(|s| s.name == name).unwrap();
    assert_eq!(
        state("wrapped").url.as_deref(),
        Some("https://w.example/mcp")
    );
    assert_eq!(state("plane").state, ImportState::Blocked);
    assert!(state("plane").headers.is_empty() && !state("plane").hint.contains("sk-abc"));
    assert!(list.skills.iter().all(|skill| skill.name != "vendetta"));
    import(
        &paths,
        &ImportRequest::Remove {
            skills: vec!["proton-pass".into(), "vendetta".into()],
            servers: vec!["brave".into(), "wrapped".into()],
            paths: vec![
                paths.config.join("skills/proton-pass"),
                paths.config.join("skills/vendetta"),
            ],
        },
    )
    .unwrap();
    let text = fs::read_to_string(&paths.state).unwrap();
    assert!(text.contains("\"numStartups\": 7"));
    assert!(
        text.contains("\"plane\"") && text.contains("\"fs\"") && text.contains("\"projects\": {}")
    );
    assert!(!text.contains("brave") && !text.contains("wrapped"));
    assert!(!paths.config.join("skills/proton-pass").exists());
    assert!(paths.config.join("skills/vendetta/SKILL.md").exists());
}

#[test]
fn a_server_stays_when_claude_is_missing_fails_or_leaves_it() {
    let directory = tempfile::tempdir().unwrap();
    let mut paths = seed(directory.path());
    let before = fs::read_to_string(&paths.state).unwrap();
    for claude in [
        directory.path().join("no-claude"),
        stub(directory.path(), "exit 1"),
        stub(directory.path(), "exit 0"),
    ] {
        paths.claude = claude;
        let Imported::Done(done) = import(
            &paths,
            &ImportRequest::Remove {
                skills: vec![],
                servers: vec!["brave".into()],
                paths: vec![],
            },
        )
        .unwrap() else {
            panic!("done")
        };
        assert!(done.removed.servers.is_empty());
        assert_eq!(done.skipped.len(), 1, "{done:?}");
        assert_eq!(fs::read_to_string(&paths.state).unwrap(), before);
    }
}

#[test]
fn a_tests_own_home_holds_claudes_tools_folders_whatever_else_names_them() {
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::set_var("VENDETTA_TEST_HARNESS_HOME", "/t/home");
        std::env::set_var("CLAUDE_CONFIG_DIR", "/elsewhere");
    }
    let paths = crate::tools::Paths::current().unwrap();
    assert_eq!(paths.config, std::path::PathBuf::from("/t/home/.claude"));
    assert_eq!(
        paths.state,
        std::path::PathBuf::from("/t/home/.claude/.claude.json")
    );
    // `claude mcp remove` is told that folder, so it never reaches the user's.
    let command = crate::tools::remove_command(&paths, "shop");
    let env: Vec<_> = command
        .get_envs()
        .map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned)))
        .collect();
    assert_eq!(
        env,
        vec![("CLAUDE_CONFIG_DIR".into(), Some("/t/home/.claude".into()))]
    );
}

#[test]
fn removing_servers_is_one_batch_bounded_below_the_calls_deadline() {
    // SAFETY: nextest runs each test in its own process.
    unsafe { std::env::set_var("VENDETTA_TEST_REMOVE_BUDGET_MS", "0") };
    let directory = tempfile::tempdir().unwrap();
    let paths = seed(directory.path());
    let before = fs::read_to_string(&paths.state).unwrap();
    let Imported::Done(done) = import(
        &paths,
        &ImportRequest::Remove {
            skills: Vec::new(),
            servers: vec!["brave".into(), "wrapped".into()],
            paths: vec![],
        },
    )
    .unwrap() else {
        panic!("a removal")
    };
    // Out of time: nothing asked of claude, each name said so, the file as it was.
    assert!(done.removed.servers.is_empty());
    assert_eq!(done.skipped.len(), 2);
    assert!(
        done.skipped
            .iter()
            .all(|row| row.why.contains("ran out of time")),
        "{:?}",
        done.skipped
    );
    assert_eq!(fs::read_to_string(&paths.state).unwrap(), before);
}
