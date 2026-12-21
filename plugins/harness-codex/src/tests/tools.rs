//! The central tools in Codex, over a temporary Codex home.

use super::*;
use crate::tools::{import, register};
use std::{
    fs,
    path::{Path, PathBuf},
};
use vendetta_harness::{
    conformance::{ToolsExpect, tools},
    wire::{ImportRequest, ImportState, Imported, RegisterRequest, Registered},
};

/// Codex, its tools calls answered in a temporary home.
struct InTemp(PathBuf);

impl Plugin for InTemp {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn declaration(&self) -> vendetta_protocol::Declaration {
        Codex.declaration()
    }
    fn tools_register(&self, request: &RegisterRequest) -> anyhow::Result<Registered> {
        register(&self.0, request)
    }
    fn tools_import(&self, request: &ImportRequest) -> anyhow::Result<Imported> {
        import(&self.0, request)
    }
}

const CONFIG: &str = "\
# the owner's
model = \"gpt-5\"   # kept

[mcp_servers.brave]
url = \"https://b.example/mcp\"

[mcp_servers.plane]
url = \"https://p.example/mcp\"
bearer_token_env_var = \"PLANE_TOKEN\"

[mcp_servers.refero]
url = \"https://r.example/mcp\"
http_headers = { Accept = \"text/event-stream\" }

[mcp_servers.fs]
command = \"node\"
args = [\"fs.js\"]

[mcp_servers.wrapped]
command = \"npx\"
args = [\"-y\", \"mcp-remote\", \"https://w.example/mcp\", \"--header\", \"X-Key: ${KEY}\"]

[projects.\"/w\"]
trust_level = \"trusted\"
";

/// A target folder in the layout: two skills and the gateway.
fn target(root: &Path) -> PathBuf {
    // Under Vendetta's state directory: its links are the ones that are Vendetta's.
    let _ = root;
    let dir = vendetta_protocol_rt::state_directory().join("tools/host/vendetta-tools/shared");
    for name in ["alpha", "beta"] {
        fs::create_dir_all(dir.join("skills").join(name)).unwrap();
        fs::write(
            dir.join("skills").join(name).join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {name}\n---\n"),
        )
        .unwrap();
    }
    fs::write(
        dir.join(".mcp.json"),
        r#"{"mcpServers":{"vendetta":{"type":"stdio","command":"/bin/vendetta","args":["mcp-bridge","/run/s.sock"]}}}"#,
    )
    .unwrap();
    dir
}

fn request(dir: &Path, gone: bool) -> RegisterRequest {
    RegisterRequest {
        target: "host".into(),
        dir: dir.into(),
        gone,
    }
}

#[test]
fn a_registration_links_each_skill_and_adds_the_gateway_keeping_the_config() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("config.toml"), CONFIG).unwrap();
    let dir = target(root.path());
    let done = register(&home, &request(&dir, false)).unwrap();
    assert!(done.registered && done.clashes.is_empty());
    for name in ["alpha", "beta"] {
        assert_eq!(
            fs::read_link(home.join("skills").join(name)).unwrap(),
            dir.join("skills").join(name)
        );
    }
    let text = fs::read_to_string(home.join("config.toml")).unwrap();
    // The new table sits with the other servers; taken out, the owner's text is whole.
    let block = "[mcp_servers.vendetta]\ncommand = \"/bin/vendetta\"\nargs = [\"mcp-bridge\", \"/run/s.sock\"]\n\n";
    assert_eq!(text.replace(block, ""), CONFIG);
    assert!(text.contains("[mcp_servers.vendetta]") && text.contains("mcp-bridge"));
    // Again changes nothing; gone puts the config back exactly as it was.
    register(&home, &request(&dir, false)).unwrap();
    assert_eq!(fs::read_to_string(home.join("config.toml")).unwrap(), text);
    register(&home, &request(&dir, true)).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("config.toml")).unwrap(),
        CONFIG
    );
    assert!(!home.join("skills/alpha").exists() && !home.join("skills/beta").exists());
}

#[test]
fn a_name_that_is_the_owners_is_never_replaced_and_shows_as_a_clash() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex");
    fs::create_dir_all(home.join("skills/alpha")).unwrap();
    fs::write(home.join("skills/alpha/SKILL.md"), "mine").unwrap();
    // A link of the owner's that points elsewhere is theirs too.
    let elsewhere = root.path().join("agents/beta");
    fs::create_dir_all(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, home.join("skills/beta")).unwrap();
    let dir = target(root.path());
    let done = register(&home, &request(&dir, false)).unwrap();
    let mut clashes: Vec<_> = done.clashes.iter().map(|c| c.name.as_str()).collect();
    clashes.sort();
    assert_eq!(clashes, ["alpha", "beta"]);
    assert_eq!(
        fs::read_to_string(home.join("skills/alpha/SKILL.md")).unwrap(),
        "mine"
    );
    assert_eq!(fs::read_link(home.join("skills/beta")).unwrap(), elsewhere);
    // Removing touches neither.
    register(&home, &request(&dir, true)).unwrap();
    assert!(home.join("skills/alpha/SKILL.md").is_file() && home.join("skills/beta").is_symlink());
}

#[test]
fn a_skill_the_folder_lost_loses_its_link_and_an_owners_own_vendetta_server_stays() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex");
    fs::create_dir_all(&home).unwrap();
    fs::write(
        home.join("config.toml"),
        "[mcp_servers.vendetta]\nurl = \"https://mine.example/mcp\"\n",
    )
    .unwrap();
    let dir = target(root.path());
    let done = register(&home, &request(&dir, false)).unwrap();
    assert!(
        done.clashes.iter().any(|clash| clash.name == "vendetta"),
        "{:?}",
        done.clashes
    );
    fs::remove_dir_all(dir.join("skills/beta")).unwrap();
    register(&home, &request(&dir, false)).unwrap();
    assert!(
        home.join("skills/alpha").is_symlink()
            && home.join("skills/beta").symlink_metadata().is_err()
    );
    let text = fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(text.contains("mine.example") && !text.contains("mcp-bridge"));
    register(&home, &request(&dir, true)).unwrap();
    assert!(
        fs::read_to_string(home.join("config.toml"))
            .unwrap()
            .contains("mine.example")
    );
}

fn seed(home: &Path) {
    fs::create_dir_all(home.join("skills/proton-pass")).unwrap();
    fs::write(
        home.join("skills/proton-pass/SKILL.md"),
        "---\nname: proton-pass\ndescription: Passwords\n---\n",
    )
    .unwrap();
    // Codex's own, never listed.
    fs::create_dir_all(home.join("skills/.system/imagegen")).unwrap();
    fs::write(
        home.join("skills/.system/imagegen/SKILL.md"),
        "---\nname: imagegen\n---\n",
    )
    .unwrap();
    fs::write(home.join("config.toml"), CONFIG).unwrap();
}

#[test]
fn it_satisfies_the_tools_calls() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex");
    seed(&home);
    let dir = target(root.path());
    tools(
        Box::leak(Box::new(InTemp(home))),
        &dir,
        &ToolsExpect {
            skills: &["proton-pass"],
            importable: &["brave", "refero"],
            blocked: &["plane", "wrapped"],
            not_importable: &["fs"],
        },
    );
}

#[test]
fn an_import_lists_variables_as_blocked_and_removes_only_what_was_confirmed() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex");
    seed(&home);
    let Imported::List(list) = import(&home, &ImportRequest::List).unwrap() else {
        panic!("a list")
    };
    let server = |name: &str| list.servers.iter().find(|s| s.name == name).unwrap();
    assert_eq!(server("plane").state, ImportState::Blocked);
    assert_eq!(
        server("wrapped").url.as_deref(),
        Some("https://w.example/mcp")
    );
    assert_eq!(server("wrapped").state, ImportState::Blocked);
    assert!(!format!("{:?}", server("plane")).contains("PLANE_TOKEN"));
    import(
        &home,
        &ImportRequest::Remove {
            skills: vec!["proton-pass".into()],
            servers: vec!["brave".into(), "refero".into()],
            paths: vec![home.join("skills/proton-pass")],
        },
    )
    .unwrap();
    let text = fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(text.starts_with("# the owner's\nmodel = \"gpt-5\"   # kept\n"));
    assert!(!text.contains("brave") && !text.contains("refero"));
    assert!(text.contains("[mcp_servers.plane]") && text.contains("[projects.\"/w\"]"));
    assert!(!home.join("skills/proton-pass").exists() && home.join("skills/.system").is_dir());
}

#[test]
fn a_tests_own_home_holds_codexs_tools_folders_whatever_else_names_them() {
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::set_var("VENDETTA_TEST_HARNESS_HOME", "/t/home");
        std::env::set_var("CODEX_HOME", "/elsewhere");
    }
    assert_eq!(
        crate::tools::home().unwrap(),
        std::path::PathBuf::from("/t/home/.codex")
    );
}

#[test]
fn no_servers_shared_links_the_skills_and_takes_the_gateway_entry_out() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("codex");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("config.toml"), CONFIG).unwrap();
    let dir = target(directory.path());
    // A fresh install, skills only: linked, and no gateway entry added.
    fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    assert!(register(&home, &request(&dir, false)).unwrap().registered);
    assert!(home.join("skills/alpha").exists());
    assert!(
        !fs::read_to_string(home.join("config.toml"))
            .unwrap()
            .contains("[mcp_servers.vendetta]")
    );
    // The gateway comes, then the last server is unpicked: the entry goes, the links stay.
    fs::write(
        dir.join(".mcp.json"),
        r#"{"mcpServers":{"vendetta":{"type":"stdio","command":"/bin/vendetta","args":["mcp-bridge","/run/s.sock"]}}}"#,
    )
    .unwrap();
    register(&home, &request(&dir, false)).unwrap();
    assert!(
        fs::read_to_string(home.join("config.toml"))
            .unwrap()
            .contains("[mcp_servers.vendetta]")
    );
    fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    assert!(register(&home, &request(&dir, false)).unwrap().registered);
    let held = fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(
        !held.contains("[mcp_servers.vendetta]") && held.contains("[mcp_servers.brave]"),
        "{held}"
    );
    assert!(home.join("skills/alpha").exists() && home.join("skills/beta").exists());
}

#[test]
fn an_empty_mcp_json_names_no_gateway_and_is_no_error() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex");
    fs::create_dir_all(&home).unwrap();
    let dir = target(root.path());
    fs::write(dir.join(".mcp.json"), "").unwrap();
    assert!(register(&home, &request(&dir, false)).is_ok());
}
