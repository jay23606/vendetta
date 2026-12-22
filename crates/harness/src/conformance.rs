//! What every harness must satisfy, run by each harness's own tests over
//! its fixtures: `conformance::run(&Its, &Fixtures { … })`.

use crate::{Harness, detect};
use crate::{Plugin, served::Served};
use serde_json::Value;
use vendetta_protocol::{Declaration, State};

/// What a harness's tests show it.
#[derive(Default)]
pub struct Fixtures<'a> {
    /// Process names and NUL-separated command lines that are its agents.
    pub agents: &'a [(&'a str, &'a [u8])],
    /// Ones that are not: its services, other programs, prompts naming it.
    pub not_agents: &'a [(&'a str, &'a [u8])],
    /// Hook events and their input, with the state each records, or none
    /// for an event it ignores.
    pub hook_events: &'a [(&'a str, Value, Option<State>)],
    /// Pane titles as `(terminal, conversation, project, cwd)` and the
    /// agent's title its declared rule makes of each.
    pub pane_titles: &'a [PaneTitleCase<'a>],
}

/// A pane's title, the conversation's own, the project and working
/// directory, and the agent's title they make.
pub type PaneTitleCase<'a> = (&'a str, Option<&'a str>, &'a str, &'a str, &'a str);

/// Panics, naming the rule, where `plugin` breaks the contract.
pub fn run(plugin: &'static dyn Plugin, fixtures: &Fixtures<'_>) {
    let declaration = plugin.declaration();
    let id = declaration.id.clone();
    if let Err(error) = crate::check(&declaration) {
        panic!("{id}'s declaration is refused: {error:#}");
    }
    let declared: Declaration = serde_json::from_str(&crate::declare(plugin).unwrap()).unwrap();
    assert_eq!(
        declared, declaration,
        "{id}'s declaration must survive JSON"
    );
    assert_eq!(
        Served::new(plugin).hello().unwrap().id,
        id,
        "{id} must answer hello as itself"
    );

    let detect = &declaration.detect;
    assert!(
        !detect.names.is_empty() || !detect.scripts.is_empty() || !detect.python_modules.is_empty(),
        "{id} must declare how its agents are told apart"
    );
    for (name, command_line) in fixtures.agents {
        assert!(
            detect::identifies(detect, name, command_line),
            "{id} must identify {name} {}",
            String::from_utf8_lossy(command_line)
        );
    }
    for (name, command_line) in fixtures.not_agents {
        assert!(
            !detect::identifies(detect, name, command_line),
            "{id} must not identify {name} {}",
            String::from_utf8_lossy(command_line)
        );
    }

    if let Some(settings) = plugin.hook_settings() {
        assert!(!settings.events.is_empty(), "{id}'s hooks run on no event");
        assert!(
            !settings.file.is_empty() && !settings.folder.is_empty(),
            "{id}'s hook settings name no file"
        );
        let handler = (settings.handler)("'/bin/x' hook");
        assert!(
            handler.to_string().contains("/bin/x"),
            "{id}'s hook handler must run the command it is given"
        );
    }
    for (event, input, state) in fixtures.hook_events {
        assert_eq!(
            plugin.hook_status(event, input).map(|status| status.state),
            *state,
            "{id}'s hook event {event}"
        );
    }

    for (terminal, conversation, project, cwd, expected) in fixtures.pane_titles {
        let title = declaration
            .pane_title
            .apply(terminal, *conversation, project, cwd);
        assert_eq!(&title, expected, "{id}'s pane title of {terminal:?}");
    }

    if declaration.has(vendetta_protocol::Capability::Completes) {
        let prompt = "Say yes.";
        let command = Served::new(plugin)
            .complete_command(&crate::wire::CompleteRequest {
                prompt: prompt.into(),
                effort: Some("low".into()),
                model: None,
                program: Vec::new(),
            })
            .unwrap_or_else(|error| {
                panic!("{id} declares completes but gives no command: {error:#}")
            });
        assert!(
            command.stdin.as_deref() == Some(prompt)
                || command.argv.iter().any(|arg| arg.contains(prompt)),
            "{id}'s complete_command must carry the prompt"
        );
    }

    if declaration.has(vendetta_protocol::Capability::Talks) {
        let system = "Answer in one short sentence.";
        let command = Served::new(plugin)
            .talk_command(&crate::wire::TalkRequest {
                system: system.into(),
                effort: Some("low".into()),
                model: None,
                ..Default::default()
            })
            .unwrap_or_else(|error| panic!("{id} declares talks but gives no command: {error:#}"));
        assert!(
            command.argv.iter().any(|arg| arg.contains(system)),
            "{id}'s talk_command must carry the instructions"
        );
    }

    if let Some(extension) = plugin.extension().unwrap() {
        assert!(!extension.files.is_empty(), "{id}'s extension has no files");
        assert!(
            !extension.next.is_empty(),
            "{id}'s extension says nothing to do next"
        );
        for file in &extension.files {
            assert!(
                file.path.is_absolute() && !file.contents.is_empty(),
                "{id}'s extension file {} must be absolute and not empty",
                file.path.display()
            );
        }
    }
}

/// What a harness's config holds before [`tools`] runs, which its own test
/// seeds in a temporary config: the names `tools_import` must list.
#[derive(Default)]
pub struct ToolsExpect<'a> {
    /// Skills in the harness's own folders.
    pub skills: &'a [&'a str],
    /// HTTP servers whose headers hold nothing secret.
    pub importable: &'a [&'a str],
    /// Servers with a literal secret or `${VAR}` in a header.
    pub blocked: &'a [&'a str],
    /// Other servers (stdio).
    pub not_importable: &'a [&'a str],
}

/// What a registration's files are on disk: each file's, folder's and
/// folder entry's inode, modification time and size, so a rewrite with the
/// same content still shows.
fn on_disk(paths: &[std::path::PathBuf]) -> Vec<(std::path::PathBuf, u64, i64, i64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let mut seen = Vec::new();
    let mut note = |path: &std::path::Path| {
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            seen.push((
                path.to_owned(),
                meta.ino(),
                meta.mtime(),
                meta.mtime_nsec(),
                meta.len(),
            ));
        }
    };
    for path in paths {
        note(path);
        if path.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(path)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .collect();
            entries.sort();
            for entry in entries {
                note(&entry);
            }
        }
    }
    seen
}

/// `line`'s code without its comments: `//` to the end (never a URL's `://`)
/// and `/* … */`, which may span lines (`in_block` carries that over; `#` lines
/// of a script are code here, so a path there still counts).
fn code_of(line: &str, in_block: &mut bool) -> String {
    let mut code = String::new();
    let mut rest = line;
    loop {
        if *in_block {
            let Some(end) = rest.find("*/") else {
                return code;
            };
            *in_block = false;
            rest = &rest[end + 2..];
            continue;
        }
        let line_comment = rest
            .match_indices("//")
            .find(|(at, _)| !rest[..*at].ends_with(':'))
            .map(|(at, _)| at);
        let block = rest.find("/*");
        match (line_comment, block) {
            (Some(at), Some(open)) if open < at => {
                code.push_str(&rest[..open]);
                *in_block = true;
                rest = &rest[open + 2..];
            }
            (Some(at), _) => {
                code.push_str(&rest[..at]);
                return code;
            }
            (None, Some(open)) => {
                code.push_str(&rest[..open]);
                *in_block = true;
                rest = &rest[open + 2..];
            }
            (None, None) => {
                code.push_str(rest);
                return code;
            }
        }
    }
}

/// Whether `code` names a `.agents` path: in a string such as `".agents"`,
/// `"~/.agents/skills"` or a template literal, never a field (`self.agents`).
fn names_agents_path(code: &str) -> bool {
    code.match_indices(".agents").any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + ".agents".len()..].chars().next();
        matches!(before, Some('"' | '/' | '\'' | '`'))
            && matches!(after, None | Some('"' | '/' | '\'' | '`'))
    })
}

/// `~/.agents/skills` is read only by the library's `agents` import source,
/// never by a harness: harness `id`'s code (its `src/` and `integrations/`)
/// names no `.agents` path. Run from the harness's own tests, whose package
/// folder is `plugins/harness-ID`; the contract's own stand-ins are not looked at.
fn names_no_agents_folder(id: &str) {
    let package = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("run under cargo, which names the package"),
    );
    let folder = package.file_name().unwrap_or_default().to_string_lossy();
    if folder == "harness" {
        return;
    }
    assert_eq!(
        folder,
        format!("harness-{id}"),
        "{id}'s tests run in another package"
    );
    let mut found = Vec::new();
    assert!(package.join("src").is_dir(), "{id} has no src/");
    // `integrations/`, when the harness has one.
    let mut stack: Vec<_> = [package.join("src"), package.join("integrations")]
        .into_iter()
        .filter(|path| path.is_dir())
        .collect();
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .flatten()
                    .map(|entry| entry.path()),
            );
        } else if path.starts_with(package.join("integrations"))
            || path.extension().is_some_and(|ext| ext == "rs")
        {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let mut in_block = false;
            for (number, line) in text.lines().enumerate() {
                if names_agents_path(&code_of(line, &mut in_block)) {
                    found.push(format!("{}:{}", path.display(), number + 1));
                }
            }
        }
    }
    assert!(found.is_empty(), "{id} names ~/.agents: {found:?}");
}

/// Panics, naming the rule, where `plugin` breaks the central tools calls.
/// `dir` is a folder in the target layout; the plugin's config must be a
/// temporary one seeded as `expect` says.
pub fn tools(plugin: &'static dyn Plugin, dir: &std::path::Path, expect: &ToolsExpect<'_>) {
    use crate::Harness;
    use crate::wire::{ImportRequest, ImportState, Imported, RegisterRequest};
    use std::collections::BTreeSet;
    let id = plugin.declaration().id;
    names_no_agents_folder(&id);
    let harness = Served::unguarded(plugin);
    let register = |target: &str, dir: &std::path::Path, gone| {
        harness.tools_register(&RegisterRequest {
            target: target.into(),
            dir: dir.to_owned(),
            gone,
        })
    };
    let list = || match harness.tools_import(&ImportRequest::List) {
        Ok(Imported::List(list)) => list,
        other => panic!("{id}'s tools_import list answered {other:?}"),
    };

    assert!(
        register("host", std::path::Path::new("relative"), false).is_err(),
        "{id} must refuse a relative folder"
    );
    assert!(
        register("../x", dir, false).is_err(),
        "{id} must refuse a target that is no target"
    );
    let first = register("host", dir, false)
        .unwrap_or_else(|error| panic!("{id} could not register {}: {error:#}", dir.display()));
    assert!(
        first.registered && !first.how.is_empty(),
        "{id} must say how"
    );
    let files = first.paths.clone();
    let held = on_disk(&files);
    assert_eq!(
        register("host", dir, false).unwrap(),
        first,
        "{id}'s registration must be idempotent"
    );
    assert_eq!(
        on_disk(&files),
        held,
        "{id} must write nothing registering the same folder again"
    );
    let removed = register("host", dir, true).unwrap();
    assert!(removed.removed, "{id} must remove a gone folder");
    assert_eq!(
        register("host", dir, true).unwrap(),
        removed,
        "{id}'s removal must be idempotent"
    );
    assert!(
        register("host", dir, false).unwrap().registered,
        "{id} must register again after removal"
    );

    // A read-only folder registers: nothing is written inside it.
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(dir) {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            let held = register("host", dir, false);
            std::fs::set_permissions(dir, meta.permissions()).unwrap();
            assert!(
                held.as_ref().is_ok_and(|done| done.registered),
                "{id} must register a read-only folder: {held:?}"
            );
        }
    }
    // A folder that is not there yet registers, and again once it is; a folder
    // that is removed unregisters.
    if dir.parent().is_some_and(std::path::Path::is_dir) {
        let late = dir.with_file_name(format!(
            "{}-late",
            dir.file_name().unwrap().to_string_lossy()
        ));
        let _ = std::fs::remove_dir_all(&late);
        let first = register("late", &late, false);
        assert!(
            first.as_ref().is_ok_and(|done| done.registered),
            "{id} must register a folder that is not there yet: {first:?}"
        );
        std::fs::create_dir_all(late.join("skills")).unwrap();
        assert!(
            register("late", &late, false).is_ok_and(|done| done.registered),
            "{id} must register again once the folder is there"
        );
        // Both again, as a worker's start does: nothing moves, the order of
        // entries included.
        let held = on_disk(&files);
        for target in [("host", dir), ("late", late.as_path())] {
            register(target.0, target.1, false).unwrap();
        }
        assert_eq!(
            on_disk(&files),
            held,
            "{id} must write nothing registering the same folders again"
        );
        std::fs::remove_dir_all(&late).unwrap();
        assert!(
            register("late", &late, true).is_ok_and(|done| done.removed),
            "{id} must unregister a folder that was removed"
        );
    }
    // A reload names sessions only when one is needed, each in a known state.
    let reloaded = harness
        .tools_reload(&crate::wire::ReloadRequest {
            target: "host".into(),
            dir: dir.to_owned(),
            revision: 1,
            skills: "sha256:00".into(),
            gateway: false,
        })
        .unwrap_or_else(|error| panic!("{id} could not answer a reload: {error:#}"));
    assert!(
        reloaded.needed || reloaded.sessions.is_empty(),
        "{id} named sessions but said none was needed"
    );

    let names = |servers: &[crate::wire::ImportServer], state| {
        servers
            .iter()
            .filter(|server| server.state == state)
            .map(|server| server.name.clone())
            .collect::<BTreeSet<_>>()
    };
    let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>();
    let before = list();
    assert_eq!(before.harness, id.to_string(), "{id} lists as itself");
    assert_eq!(
        before
            .skills
            .iter()
            .map(|s| s.name.clone())
            .collect::<BTreeSet<_>>(),
        set(expect.skills),
        "{id}'s skills"
    );
    for (state, expected) in [
        (ImportState::Importable, expect.importable),
        (ImportState::Blocked, expect.blocked),
        (ImportState::NotImportable, expect.not_importable),
    ] {
        assert_eq!(
            names(&before.servers, state),
            set(expected),
            "{id}'s {state:?} servers"
        );
    }
    for server in &before.servers {
        match server.state {
            ImportState::Importable => {
                assert!(server.url.is_some(), "{id}: {} has no url", server.name)
            }
            ImportState::Blocked => assert!(
                server.headers.is_empty() && !server.hint.is_empty(),
                "{id}: a blocked server gives no header and says why"
            ),
            ImportState::NotImportable => {
                assert!(
                    !server.hint.is_empty(),
                    "{id}: say why {} is not importable",
                    server.name
                )
            }
        }
    }

    let unknown = harness
        .tools_import(&ImportRequest::Remove {
            skills: vec!["no-such-skill".into()],
            servers: vec!["no-such-server".into()],
            paths: Vec::new(),
        })
        .unwrap_or_else(|error| panic!("{id} must skip a name it does not hold: {error:#}"));
    match unknown {
        Imported::Done(done) => assert!(
            done.removed.skills.is_empty()
                && done.removed.servers.is_empty()
                && done.skipped.len() == 2,
            "{id} must report an unknown name skipped, removing nothing"
        ),
        other => panic!("{id}'s remove answered {other:?}"),
    }
    assert_eq!(list(), before, "{id}: removing nothing changes nothing");

    let confirmed = ImportRequest::Remove {
        skills: expect.skills.iter().map(|n| n.to_string()).collect(),
        servers: expect.importable.iter().map(|n| n.to_string()).collect(),
        paths: before
            .skills
            .iter()
            .map(|skill| skill.path.clone())
            .collect(),
    };
    harness.tools_import(&confirmed).unwrap();
    let after = list();
    assert!(after.skills.is_empty(), "{id} must remove the skills asked");
    assert_eq!(
        after
            .servers
            .iter()
            .map(|s| s.name.clone())
            .collect::<BTreeSet<_>>(),
        set(&[expect.blocked, expect.not_importable].concat()),
        "{id} must remove only the servers asked"
    );
    harness.tools_import(&confirmed).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Plugin;
    use crate::wire::*;
    use anyhow::Result;
    use std::sync::Mutex;
    use vendetta_protocol::Declaration;

    /// An in-memory config: the conformance has to hold for any harness.
    struct Memory {
        registered: Mutex<bool>,
        skills: Mutex<Vec<String>>,
        servers: Mutex<Vec<(String, ImportState)>>,
    }

    impl Plugin for Memory {
        fn id(&self) -> &'static str {
            "memory"
        }
        fn declaration(&self) -> Declaration {
            serde_json::from_value(serde_json::json!({
                "id": "memory", "name": "Memory",
                "icon": {"glyph": "M", "fallback": "Memory", "color": "#000000"},
                "capabilities": [], "detect": {"names": ["memory"]},
            }))
            .unwrap()
        }
        fn tools_register(&self, request: &RegisterRequest) -> Result<Registered> {
            *self.registered.lock().unwrap() = !request.gone;
            Ok(Registered {
                registered: !request.gone,
                removed: request.gone,
                how: "in memory".into(),
                clashes: Vec::new(),
                paths: Vec::new(),
            })
        }
        fn tools_import(&self, request: &ImportRequest) -> Result<Imported> {
            let mut skills = self.skills.lock().unwrap();
            let mut servers = self.servers.lock().unwrap();
            Ok(match request {
                ImportRequest::List => Imported::List(ImportList {
                    harness: "memory".into(),
                    skills: skills
                        .iter()
                        .map(|name| ImportSkill {
                            name: name.clone(),
                            description: String::new(),
                            path: format!("/s/{name}").into(),
                            real_path: format!("/s/{name}").into(),
                            files: 1,
                            bytes: 1,
                        })
                        .collect(),
                    servers: servers
                        .iter()
                        .map(|(name, state)| ImportServer {
                            name: name.clone(),
                            state: *state,
                            url: (*state == ImportState::Importable)
                                .then(|| "https://x.example/mcp".into()),
                            headers: Default::default(),
                            hint: if *state == ImportState::Importable {
                                String::new()
                            } else {
                                "why".into()
                            },
                        })
                        .collect(),
                }),
                ImportRequest::Remove {
                    skills: asked_skills,
                    servers: asked_servers,
                    ..
                } => {
                    let mut done = ImportDone::default();
                    for name in asked_skills {
                        if let Some(at) = skills.iter().position(|n| n == name) {
                            done.removed.skills.push(skills.remove(at));
                        } else {
                            done.skipped.push(Skipped {
                                name: name.clone(),
                                why: "not found".into(),
                            });
                        }
                    }
                    for name in asked_servers {
                        if let Some(at) = servers.iter().position(|(n, _)| n == name) {
                            done.removed.servers.push(servers.remove(at).0);
                        } else {
                            done.skipped.push(Skipped {
                                name: name.clone(),
                                why: "not found".into(),
                            });
                        }
                    }
                    Imported::Done(done)
                }
            })
        }
    }

    #[test]
    fn an_agents_path_is_named_and_a_field_or_comment_is_not() {
        let named = |text: &str| {
            let mut in_block = false;
            text.lines()
                .any(|line| names_agents_path(&code_of(line, &mut in_block)))
        };
        for yes in [
            r#"let skills = home.join(".agents").join("skills");"#,
            r#"const SHARED: &str = "~/.agents/skills";"#,
            r#"let url = "https://x.example"; home.join(".agents")"#,
            r#"*dir = home.join(".agents");"#,
            "join(home, '.agents', 'skills')",
            "const dir = `${home}/.agents`;",
            "path.join(home, `.agents`)",
            "/* a note */ home.join(\".agents\")",
        ] {
            assert!(named(yes), "{yes}");
        }
        for no in [
            "let n = self.agents.len();",
            "/// read from `~/.agents/skills` by the library",
            "foo(); // not ~/.agents here",
            "const defined = (await breakdown(api))?.agents ?? [];",
            "/* spans\n * ~/.agents/skills\n */ let x = 1;",
        ] {
            assert!(!named(no), "{no}");
        }
    }

    #[test]
    fn a_conforming_harness_passes_the_tools_rules() {
        let memory: &'static Memory = Box::leak(Box::new(Memory {
            registered: Mutex::new(false),
            skills: Mutex::new(vec!["proton-pass".into()]),
            servers: Mutex::new(vec![
                ("brave".into(), ImportState::Importable),
                ("plane".into(), ImportState::Blocked),
                ("fs".into(), ImportState::NotImportable),
            ]),
        }));
        tools(
            memory,
            std::path::Path::new("/t/host/shared"),
            &ToolsExpect {
                skills: &["proton-pass"],
                importable: &["brave"],
                blocked: &["plane"],
                not_importable: &["fs"],
            },
        );
        assert!(*memory.registered.lock().unwrap());
    }

    #[test]
    #[should_panic(expected = "idempotent")]
    fn a_harness_whose_registration_differs_the_second_time_fails() {
        struct Flip(Mutex<u32>);
        impl Plugin for Flip {
            fn id(&self) -> &'static str {
                "flip"
            }
            fn declaration(&self) -> Declaration {
                serde_json::from_value(serde_json::json!({
                    "id": "flip", "name": "Flip",
                    "icon": {"glyph": "F", "fallback": "Flip", "color": "#000000"},
                    "capabilities": [], "detect": {"names": ["flip"]},
                }))
                .unwrap()
            }
            fn tools_register(&self, request: &RegisterRequest) -> Result<Registered> {
                let mut count = self.0.lock().unwrap();
                *count += 1;
                Ok(Registered {
                    registered: !request.gone,
                    removed: request.gone,
                    how: format!("call {count}"),
                    clashes: Vec::new(),
                    paths: Vec::new(),
                })
            }
        }
        tools(
            Box::leak(Box::new(Flip(Mutex::new(0)))),
            std::path::Path::new("/t/host/shared"),
            &ToolsExpect::default(),
        );
    }
}
