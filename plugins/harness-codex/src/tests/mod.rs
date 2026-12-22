//! The harness's tests: conformance, and what its records read as, over
//! `Served` in this process and again over a loopback socket.

mod edits;
mod sessions;
mod support;
mod titles;
mod tools;
mod transcripts;
mod usage;
mod watch;

use super::*;

#[test]
fn it_conforms() {
    use vendetta_harness::conformance::{Fixtures, run};
    run(
        &Codex,
        &Fixtures {
            agents: &[("codex", b"codex\0"), ("codex", b"codex\0resume\0--last\0")],
            not_agents: &[("node", b"node\0codex\0"), ("bash", b"bash\0-c\0codex\0")],
            hook_events: &[
                (
                    "SessionStart",
                    serde_json::json!({}),
                    Some(vendetta_protocol::State::Idle),
                ),
                (
                    "UserPromptSubmit",
                    serde_json::json!({}),
                    Some(vendetta_protocol::State::Running),
                ),
                ("Unheard", serde_json::json!({}), None),
            ],
            pane_titles: &[
                (
                    "⠋ Fix the build",
                    Some("Named"),
                    "app",
                    "/w/app",
                    "Fix the build",
                ),
                ("⠋ codex", Some("Named"), "app", "/w/app", "Named"),
                ("OMP", Some("Named"), "app", "/w/app", "Named"),
                ("app", Some("Named"), "app", "/w/other", "Named"),
                ("other", Some("Named"), "app", "/w/other", "Named"),
                ("", Some("Named"), "app", "/w/app", "Named"),
                ("", None, "app", "/w/app", ""),
                ("codex", Some(""), "app", "/w/app", "codex"),
                (
                    "⠏ project",
                    Some("Fix authentication"),
                    "project",
                    "/work/project",
                    "Fix authentication",
                ),
                (
                    "Deploying staging",
                    Some("Fix authentication"),
                    "project",
                    "/work/project",
                    "Deploying staging",
                ),
                ("⠏ project", None, "project", "/work/project", "project"),
            ],
        },
    );
}

#[test]
fn arguments_sent_as_json_text_become_objects() {
    let text = Value::String("{\"cmd\":\"ls\"}".into());
    assert_eq!(Codex.call_input(&text)["cmd"], "ls");
    let plain = Value::String("ls".into());
    assert_eq!(*Codex.call_input(&plain), plain);
}

#[test]
fn codex_user_messages_count_and_other_records_do_not() {
    let line = serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":"Fix it"}});
    assert_eq!(Codex.user_text(&line).as_deref(), Some("Fix it"));
    let item = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[]}});
    assert_eq!(Codex.user_text(&item), None);
}

#[test]
fn a_rewrite_runs_exec_ephemeral_without_the_users_config() {
    let command = Codex
        .complete_command(&vendetta_harness::wire::CompleteRequest {
            prompt: "Rewrite this".into(),
            effort: Some("low".into()),
            model: None,
            program: Vec::new(),
        })
        .unwrap();
    assert_eq!(command.argv[..2], ["codex", "exec"]);
    // The worker's configured program runs in place of codex.
    let configured = Codex
        .complete_command(&vendetta_harness::wire::CompleteRequest {
            program: vec!["/opt/b/codex-b".into(), "--lead".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(configured.argv[..3], ["/opt/b/codex-b", "--lead", "exec"]);
    for flag in [
        "--ephemeral",
        "--ignore-user-config",
        "--ignore-rules",
        "--skip-git-repo-check",
    ] {
        assert!(command.argv.contains(&flag.to_owned()), "{flag}");
    }
    assert!(
        command
            .argv
            .windows(2)
            .any(|pair| pair == ["--sandbox", "read-only"])
    );
    assert!(
        command
            .argv
            .contains(&"model_reasoning_effort=\"low\"".to_owned())
    );
    assert_eq!(command.argv.last().map(String::as_str), Some("-"));
    assert_eq!(command.stdin.as_deref(), Some("Rewrite this"));
}

/// Codex 0.179 logs a prompt as a completed item, not a `user_message`.
#[test]
fn a_prompt_reads_the_same_in_either_format_codex_logs_it_in() {
    use vendetta_harness::Plugin;
    let item = |kind: &str, content: serde_json::Value| {
        serde_json::json!({"type":"event_msg","payload":{
            "type":"item_completed","thread_id":"t","turn_id":"u",
            "item":{"type":kind,"id":"i","client_id":"c","content":content}}})
    };
    let text = |text: &str| serde_json::json!({"type":"text","text":text,"text_elements":[]});
    let image = serde_json::json!({"type":"local_image","path":"/tmp/a.png"});
    let older = serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":"Fix it"}});
    for prompt in [
        older,
        item(
            "UserMessage",
            serde_json::json!([image, text("Fix "), text("it")]),
        ),
    ] {
        assert_eq!(Codex.user_text(&prompt).as_deref(), Some("Fix it"));
        assert!(Codex.is_user_input(&prompt) && Codex.is_logged_prompt(&prompt));
        assert!(Codex.reminder_content(&prompt).is_some());
    }
    let reply = item(
        "AgentMessage",
        serde_json::json!([{"type":"Text","text":"Done"}]),
    );
    assert_eq!(Codex.user_text(&reply), None);
    assert!(!Codex.is_user_input(&reply) && Codex.reminder_content(&reply).is_none());
}

#[test]
fn workflows_go_in_as_developer_instructions_one_toml_string() {
    use vendetta_harness::Plugin;
    let text = "Review first.\n\"Quoted\" and a \\ backslash.";
    let arguments = Codex.instructions_arguments(text);
    assert_eq!(arguments[0], "-c");
    let (key, value) = arguments[1].split_once('=').unwrap();
    assert_eq!(key, "developer_instructions");
    // A TOML basic string is JSON's: it reads back whole.
    assert_eq!(serde_json::from_str::<String>(value).unwrap(), text);
    assert!(!value.contains('\n'), "one argument line: {value}");
}

#[test]
fn a_hook_run_under_the_configured_program_or_plain_codex_is_codexs_agent() {
    use std::collections::{BTreeMap, HashMap};
    use vendetta_harness::{
        Plugin, detect,
        hooks::{Holder, holder},
    };
    let tree = |agent: &str| {
        HashMap::from([
            (1, (1, "systemd".to_owned())),
            (10, (1, "tmux: server".to_owned())),
            (20, (10, agent.to_owned())),
            (30, (20, "vendetta-harness-codex".to_owned())),
        ])
    };
    let state = vendetta_protocol_rt::state_directory();
    detect::write_programs(
        &state,
        &BTreeMap::from([(
            "codex".to_owned(),
            vec!["codex-b".to_owned(), "--lead".to_owned()],
        )]),
    )
    .unwrap();
    let declared = Codex.declaration().detect;
    let configured = detect::own(&Codex).expect("the worker's configured program");
    // A program named other than the harness is its agent only through
    // the command its worker runs it as.
    assert_eq!(holder(30, &tree("codex-b"), &Codex, &declared), None);
    assert_eq!(
        holder(30, &tree("codex-b"), &Codex, &configured),
        Some(Holder::Agent(20))
    );
    // A plain codex Vendetta did not start still is.
    assert_eq!(
        holder(30, &tree("codex"), &Codex, &declared),
        Some(Holder::Agent(20))
    );
    assert_eq!(holder(30, &tree("other"), &Codex, &configured), None);
    // A permission request its hook reports reads as one.
    assert_eq!(
        Codex
            .hook_status(
                "PermissionRequest",
                &serde_json::json!({"tool_name":"shell"})
            )
            .map(|status| status.state),
        Some(vendetta_protocol::State::Approval)
    );
    detect::write_programs(&state, &BTreeMap::new()).unwrap();
    assert!(detect::own(&Codex).is_none());
}

#[test]
fn settings_schema_is_current() {
    vendetta_protocol::plugin_settings::check_settings_schema::<Settings>("harness-codex");
}
