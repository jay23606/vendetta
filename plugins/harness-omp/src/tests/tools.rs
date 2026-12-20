//! The central tools in omp, over a temporary agent folder.

use super::*;
use crate::tools::{directories, import, register};
use std::{
    fs,
    path::{Path, PathBuf},
};
use vendetta_harness::{
    conformance::{ToolsExpect, tools},
    wire::{ImportRequest, ImportState, Imported, RegisterRequest, Registered},
};

/// omp, its tools calls answered in a temporary agent folder.
struct InTemp(PathBuf);

impl Plugin for InTemp {
    fn id(&self) -> &'static str {
        "omp"
    }
    fn declaration(&self) -> vendetta_protocol::Declaration {
        Omp.declaration()
    }
    fn tools_register(&self, request: &RegisterRequest) -> Result<Registered> {
        register(&self.0, request)
    }
    fn tools_import(&self, request: &ImportRequest) -> Result<Imported> {
        import(&self.0, request)
    }
}

/// A config like the owner's: comments, blank lines, nesting, a flow list,
/// quoted values, and a `skills` of its own.
const OWNERS: &str = "\
# omp, the owner's
symbolPreset: nerd   # glyphs

composer:
  shape: claude
theme:
  dark: dark-catppuccin
modelRoles:
  smol: openai-codex/gpt-5.6-sol
  default: \"anthropic/claude-opus-5-5:medium\"
tags: [a, b]
mcp:
  notifications: true

# last
completion:
  tabs: 4
";

const WITH_SKILLS: &str = "\
# omp, the owner's
skills:
  # the owner's own
  customDirectories:
    - ~/mine/skills   # kept
  enableCodexUser: false
theme: dark
";

fn gateway(folder: &Path) {
    fs::create_dir_all(folder).unwrap();
    fs::write(
        folder.join(".mcp.json"),
        r#"{"mcpServers":{"vendetta":{"type":"stdio","command":"/bin/vendetta","args":["mcp-bridge","/run/s.sock"]}}}"#,
    )
    .unwrap();
}

#[test]
fn a_directory_is_added_and_removed_with_the_rest_of_the_file_untouched() {
    let folder = Path::new("/state/tools/host/shared");
    let added = directories(OWNERS, folder, false).unwrap().unwrap();
    // Everything of the owner's is byte for byte where it was; only lines were added.
    assert!(added.starts_with(OWNERS.trim_end_matches('\n')));
    assert!(
        added.contains("customDirectories:") && added.contains("/state/tools/host/shared/skills")
    );
    assert_eq!(directories(&added, folder, false).unwrap(), None);
    let removed = directories(&added, folder, true).unwrap().unwrap();
    assert!(!removed.contains("/state/tools"));
    assert!(removed.starts_with(OWNERS.trim_end_matches('\n')));
    assert_eq!(directories(OWNERS, folder, true).unwrap(), None);
}

#[test]
fn the_owners_own_skills_entries_and_comments_stay() {
    let folder = Path::new("/state/tools/host/shared");
    let added = directories(WITH_SKILLS, folder, false).unwrap().unwrap();
    assert!(added.contains("- ~/mine/skills   # kept"));
    assert!(added.contains("# the owner's own") && added.contains("enableCodexUser: false"));
    assert!(added.contains("/state/tools/host/shared/skills"));
    let removed = directories(&added, folder, true).unwrap().unwrap();
    assert_eq!(removed.trim_end(), WITH_SKILLS.trim_end());
}

#[test]
fn an_empty_or_new_config_gets_just_the_entry_and_a_broken_one_is_refused() {
    let folder = Path::new("/state/tools/host/shared");
    let text = directories("", folder, false).unwrap().unwrap();
    assert!(
        text.contains("customDirectories:") && text.contains("/state/tools/host/shared/skills")
    );
    assert_eq!(directories("", folder, true).unwrap(), None);
    assert!(directories("a: [b", folder, false).is_err());
}

#[test]
fn a_registration_edits_both_files_and_keeps_the_owners_own_vendetta_server() {
    let directory = tempfile::tempdir().unwrap();
    let agent = directory.path().join("agent");
    fs::create_dir_all(&agent).unwrap();
    fs::write(agent.join("config.yml"), OWNERS).unwrap();
    fs::write(
        agent.join("mcp.json"),
        "{\n  \"mcpServers\": {\n    \"brave\": {\"type\": \"http\", \"url\": \"https://b.example/mcp\"}\n  }\n}\n",
    )
    .unwrap();
    let folder = directory.path().join("state/tools/host/shared");
    gateway(&folder);
    let request = |gone| RegisterRequest {
        target: "host".into(),
        dir: folder.clone(),
        gone,
    };
    register(&agent, &request(false)).unwrap();
    let servers: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(agent.join("mcp.json")).unwrap()).unwrap();
    assert_eq!(servers["mcpServers"]["vendetta"]["args"][0], "mcp-bridge");
    assert!(servers["mcpServers"]["brave"].is_object());
    register(&agent, &request(true)).unwrap();
    assert_eq!(
        fs::read_to_string(agent.join("config.yml"))
            .unwrap()
            .trim_end(),
        OWNERS.trim_end()
    );
    assert!(
        !fs::read_to_string(agent.join("mcp.json"))
            .unwrap()
            .contains("vendetta")
    );
    // An owner's server of that name that is not the gateway is never replaced or removed.
    fs::write(
        agent.join("mcp.json"),
        r#"{"mcpServers":{"vendetta":{"type":"http","url":"https://mine.example/mcp"}}}"#,
    )
    .unwrap();
    let done = register(&agent, &request(false)).unwrap();
    assert_eq!(done.clashes.len(), 1);
    assert_eq!(done.clashes[0].name, "vendetta");
    register(&agent, &request(true)).unwrap();
    assert!(
        fs::read_to_string(agent.join("mcp.json"))
            .unwrap()
            .contains("mine.example")
    );
}

fn seed(agent: &Path) {
    fs::create_dir_all(agent.join("skills/proton-pass")).unwrap();
    fs::write(
        agent.join("skills/proton-pass/SKILL.md"),
        "---\nname: proton-pass\ndescription: Passwords\n---\n",
    )
    .unwrap();
    fs::write(agent.join("config.yml"), OWNERS).unwrap();
    fs::write(
        agent.join("mcp.json"),
        "{\n  \"mcpServers\": {\n    \"brave\": {\"type\": \"http\", \"url\": \"https://b.example/mcp\"},\n    \"plane\": {\"type\": \"http\", \"url\": \"https://p.example/mcp\", \"headers\": {\"X-Api-Key\": \"abc\"}},\n    \"fs\": {\"type\": \"stdio\", \"command\": \"node\", \"args\": [\"fs.js\"]},\n    \"wrapped\": {\"type\": \"stdio\", \"command\": \"npx\", \"args\": [\"-y\", \"mcp-remote\", \"https://w.example/mcp\"]}\n  }\n}\n",
    )
    .unwrap();
}

#[test]
fn it_satisfies_the_tools_calls() {
    let directory = tempfile::tempdir().unwrap();
    let agent = directory.path().join("agent");
    seed(&agent);
    let folder = directory.path().join("state/tools/host/shared");
    gateway(&folder);
    tools(
        Box::leak(Box::new(InTemp(agent))),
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
fn an_import_keeps_the_other_servers_and_formatting() {
    let directory = tempfile::tempdir().unwrap();
    let agent = directory.path().join("agent");
    seed(&agent);
    import(
        &agent,
        &ImportRequest::Remove {
            skills: vec!["proton-pass".into()],
            servers: vec!["brave".into()],
            paths: vec![agent.join("skills/proton-pass")],
        },
    )
    .unwrap();
    let text = fs::read_to_string(agent.join("mcp.json")).unwrap();
    assert!(text.starts_with("{\n  \"mcpServers\": {\n    \"plane\""));
    let Imported::List(list) = import(&agent, &ImportRequest::List).unwrap() else {
        panic!("a list")
    };
    assert!(list.servers.iter().all(|s| s.name != "brave"));
    assert!(
        list.servers
            .iter()
            .any(|s| s.name == "plane" && s.state == ImportState::Blocked)
    );
}

#[test]
fn a_tests_own_home_holds_omps_tools_folders_whatever_else_names_them() {
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::set_var("VENDETTA_TEST_HARNESS_HOME", "/t/home");
        std::env::set_var("PI_CODING_AGENT_DIR", "/elsewhere");
    }
    assert_eq!(
        crate::tools::agent_folder().unwrap(),
        std::path::PathBuf::from("/t/home/.omp/agent")
    );
}

#[test]
fn no_servers_shared_registers_the_skills_and_takes_the_gateway_entry_out() {
    let directory = tempfile::tempdir().unwrap();
    let agent = directory.path().join("agent");
    fs::create_dir_all(&agent).unwrap();
    fs::write(
        agent.join("mcp.json"),
        "{\n  \"mcpServers\": {\n    \"brave\": {\"type\": \"http\", \"url\": \"https://b.example/mcp\"}\n  }\n}\n",
    )
    .unwrap();
    let folder = directory.path().join("state/tools/host/shared");
    let request = RegisterRequest {
        target: "host".into(),
        dir: folder.clone(),
        gone: false,
    };
    // A fresh install: skills only, `{"mcpServers":{}}`: registered, and no gateway entry added.
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    assert!(register(&agent, &request).unwrap().registered);
    let held = fs::read_to_string(agent.join("mcp.json")).unwrap();
    assert!(
        !held.contains("vendetta") && held.contains("brave"),
        "{held}"
    );
    assert!(
        fs::read_to_string(agent.join("config.yml"))
            .unwrap()
            .contains(&folder.join("skills").to_string_lossy().into_owned())
    );
    // The gateway comes, then the last server is unpicked: the entry goes, the skills stay.
    gateway(&folder);
    register(&agent, &request).unwrap();
    assert!(
        fs::read_to_string(agent.join("mcp.json"))
            .unwrap()
            .contains("mcp-bridge")
    );
    fs::write(folder.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    assert!(register(&agent, &request).unwrap().registered);
    let held = fs::read_to_string(agent.join("mcp.json")).unwrap();
    assert!(
        !held.contains("vendetta") && held.contains("brave"),
        "{held}"
    );
    assert!(
        fs::read_to_string(agent.join("config.yml"))
            .unwrap()
            .contains(&folder.join("skills").to_string_lossy().into_owned())
    );
}

#[test]
fn a_quoted_entry_is_found_by_its_value_not_its_text() {
    let folder = Path::new("/state/tools/host/shared");
    let quoted = "skills:\n  customDirectories:\n    - \"/state/tools/host/shared/skills\"\n    - ~/mine/skills\n";
    // Registered already: nothing is added twice.
    assert_eq!(directories(quoted, folder, false).unwrap(), None);
    // Gone: the quoted entry is removed, the owner's stays.
    let after = directories(quoted, folder, true).unwrap().unwrap();
    assert!(
        !after.contains("/state/tools/host/shared") && after.contains("~/mine/skills"),
        "{after}"
    );
}
