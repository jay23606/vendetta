//! `vendetta-harness-agy hook`, which agy runs for each event of the plugin
//! `install` writes: it records what the event says of the agent's status,
//! and answers agy where Vendetta adds to a root conversation. A
//! conversation's start and each turn's first model call carry the owner's
//! note and workflows; a final reply whose `vendetta://` links open nothing is
//! sent back once; a `vendetta.toml` a tool wrote is checked. A subagent's
//! events are no status and get nothing. It never fails agy: any failure
//! prints nothing, which agy reads as no answer.

use crate::Agy;
use serde_json::{Value, json};
use std::{
    io::{BufRead, Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};
use vendetta_harness::{
    HookStatus,
    status::{Background, BackgroundKind, MAX_BACKGROUND},
};
use vendetta_protocol::{State, history::Activity};

/// What tells the owner's agents of Vendetta; the `vendetta` skill says the rest.
pub const OWNER_NOTE: &str = "The owner may follow and answer this session away from this terminal, from their phone or another host, through Vendetta (its app, web client, Telegram, or Discord). Read the `vendetta` skill before sending them an image, asking them a question, building a page, setting an alert or timer, or scheduling a follow-up.";

/// How long one call to the worker may take.
const WORKER_LIMIT: Duration = Duration::from_secs(3);
/// How far back from its end a transcript is read for the last reply.
const TAIL: u64 = 2 * 1024 * 1024;
/// Where the digest of the workflows a conversation was given is kept,
/// under its artifact folder, as agy's hook guide has hooks keep state.
const GIVEN: &str = "scratch/.vendetta-workflows";
/// Marks a Stop whose reply goes back for its links.
const CONTINUES: &str = "vendettaContinues";

pub fn run() {
    let mut raw = Vec::new();
    if std::io::stdin()
        .take(vendetta_harness::hooks::MAX_HOOK_INPUT as u64 + 1)
        .read_to_end(&mut raw)
        .is_err()
    {
        return;
    }
    let Ok(mut value) = serde_json::from_slice::<Value>(&raw) else {
        return;
    };
    if !root(&value) {
        return;
    }
    let answer = answer(&value);
    if answer
        .as_ref()
        .is_some_and(|answer| answer["decision"] == "continue")
    {
        value[CONTINUES] = json!(true);
    }
    if let Err(error) = record(&mut value) {
        eprintln!("{error:#}");
    }
    if let Some(answer) = answer {
        println!("{answer}");
    }
}

/// The event is the root conversation's, not a subagent's.
fn root(value: &Value) -> bool {
    let id = value["conversationId"].as_str().unwrap_or_default();
    let root = value["rootConversationId"].as_str().unwrap_or(id);
    !id.is_empty() && (root.is_empty() || root == id)
}

/// Writes the agent's status record, named as the harness SDK reads hooks.
fn record(value: &mut Value) -> anyhow::Result<()> {
    value["session_id"] = value["conversationId"].clone();
    value["hook_event_name"] = value["hookEventName"].clone();
    let raw = serde_json::to_vec(value)?;
    if let Some(mut record) = vendetta_harness::hooks::observe(&Agy, &raw)? {
        // Its questions are answered off its screen, never as native ones.
        record.question_pending = Some(false);
        // The owner's prompt the turn answers, the same turn after a brief idle.
        record.turn = value["transcriptPath"]
            .as_str()
            .filter(|_| value["hookEventName"] != "SessionStart")
            .and_then(|path| last_prompt(Path::new(path)))
            .or(record.turn.take());
        if ended_with_work(value) {
            record.background = value["transcriptPath"]
                .as_str()
                .map(|path| running_tasks(Path::new(path)))
                .unwrap_or_default();
            if record.background.is_empty() {
                record.background.push(Background {
                    id: "agy-background".into(),
                    kind: BackgroundKind::Task,
                    serving: false,
                });
            }
        }
        record.write(&vendetta_protocol::state_directory())?;
    }
    Ok(())
}

/// What one event says of the agent.
pub fn status(event: &str, value: &Value) -> Option<HookStatus> {
    let new = |state, detail: &str, activity| Some(HookStatus::new(state, detail, activity));
    match event {
        "SessionStart" => new(State::Idle, "Ready for a prompt", Activity::Started),
        "PreInvocation" | "PostInvocation" => new(State::Running, "Working", Activity::Working),
        "PreToolUse" => match value["toolCall"]["name"].as_str().unwrap_or_default() {
            "ask_question" => new(State::Input, "Question needs an answer", Activity::Input),
            "ask_permission" | "ask_custom_permission" => {
                new(State::Input, "Permission needed", Activity::Input)
            }
            tool => new(
                State::Running,
                &format!("Tool: {}", tool_name(tool)),
                Activity::Working,
            ),
        },
        "PostToolUse" => new(State::Running, "Tool complete", Activity::Working),
        "Stop" => {
            let error = value["error"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if value[CONTINUES] == true {
                new(State::Running, "Working", Activity::Working)
            } else if value["terminationReason"] == "USER_CANCELED" {
                new(State::Idle, "Interrupted", Activity::Interrupted)
            } else if error.contains("resource_exhausted") || error.contains("quota") {
                new(State::Limited, "Usage limit reached", Activity::Limited)
            } else if value["terminationReason"] == "ERROR" {
                new(State::Input, "Agent error · ready for you", Activity::Error)
            } else {
                // A turn that leaves work running ends all the same: its record
                // names that work (`ended_with_work`), which keeps it shown
                // running until agy wakes it as the work ends.
                new(
                    State::Input,
                    "Turn complete · ready for you",
                    Activity::Completed,
                )
            }
        }
        _ => None,
    }
}

/// A Stop whose turn ended with work agy started still running (`fullyIdle`
/// false), as `status` reads it a finished turn.
fn ended_with_work(value: &Value) -> bool {
    value["hookEventName"] == "Stop"
        && value["fullyIdle"] == false
        && status("Stop", value).is_some_and(|status| status.activity == Activity::Completed)
}

/// What agy writes as a background task starts, before its id.
const TASK_STARTED: &str = "Tool is running as a background task with task id: ";
/// What its message as a task ends (finished, canceled) says before the
/// task's quoted id.
const TASK_ENDED: &str = "content=Task id ";
/// How far back a transcript is read for its running tasks.
const TASKS_TAIL: u64 = 16 * 1024 * 1024;

/// The background tasks agy's transcript shows started and not yet ended,
/// oldest first: each start's record names its id, and the system message
/// agy wakes the agent with as it ends names it again.
pub fn running_tasks(transcript: &Path) -> Vec<Background> {
    let Ok(mut file) = std::fs::File::open(transcript) else {
        return Vec::new();
    };
    let length = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if file
        .seek(SeekFrom::Start(length.saturating_sub(TASKS_TAIL)))
        .is_err()
    {
        return Vec::new();
    }
    let mut running: Vec<String> = Vec::new();
    for line in std::io::BufReader::new(file.take(TASKS_TAIL)).split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        if !line.contains(TASK_STARTED) && !line.contains(TASK_ENDED) {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let content = record["content"].as_str().unwrap_or_default();
        match record["type"].as_str() {
            Some("SYSTEM_MESSAGE") => {
                for rest in content.split(TASK_ENDED).skip(1) {
                    if let Some(id) = rest
                        .strip_prefix('"')
                        .and_then(|rest| rest.split('"').next())
                    {
                        running.retain(|task| task != id);
                    }
                }
            }
            _ => {
                if let Some(id) = content
                    .split_once(TASK_STARTED)
                    .and_then(|(_, rest)| rest.split_whitespace().next())
                    && !running.iter().any(|task| task == id)
                {
                    running.push(id.to_owned());
                }
            }
        }
    }
    let tasks: Vec<Background> = running
        .into_iter()
        .map(|id| Background {
            id,
            kind: BackgroundKind::Shell,
            serving: false,
        })
        .filter(Background::valid)
        .collect();
    tasks[tasks.len().saturating_sub(MAX_BACKGROUND)..].to_vec()
}

/// A tool's name as a status shows it: agy's own names, nothing else.
fn tool_name(tool: &str) -> &str {
    if !tool.is_empty()
        && tool.len() <= 64
        && tool
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte))
    {
        tool
    } else {
        "a tool"
    }
}

/// What the hook prints for agy, if anything.
fn answer(value: &Value) -> Option<Value> {
    match value["hookEventName"].as_str()? {
        "SessionStart" => {
            let workflows = workflows();
            let mut text = OWNER_NOTE.to_owned();
            if let Some((digest, workflows)) = &workflows {
                remember(value, digest);
                if !workflows.is_empty() {
                    text = format!("{text}\n\n{workflows}");
                }
            }
            Some(system_message(&text))
        }
        "PreInvocation" if value["invocationNum"].as_u64() == Some(0) => {
            let (digest, text) = workflows()?;
            let given = given(value);
            if given.as_deref() == Some(digest.as_str()) {
                return None;
            }
            remember(value, &digest);
            // Nothing given yet and nothing to give: nothing to say.
            if given.is_none() && text.is_empty() {
                return None;
            }
            Some(system_message(&if text.is_empty() {
                "The owner's workflows given to this session earlier no longer apply.".to_owned()
            } else {
                format!(
                    "The owner's workflows for this session, in place of any given earlier:\n\n{text}"
                )
            }))
        }
        "Stop" => {
            let once = value["executionNum"].as_u64() == Some(0)
                && value["continuationActive"] != true
                && value["terminationReason"] == "NO_TOOL_CALL";
            if !once {
                return None;
            }
            let reply = last_reply(Path::new(value["transcriptPath"].as_str()?))?;
            let unresolved = broken_links(&reply);
            (!unresolved.is_empty())
                .then(|| json!({"decision": "continue", "reason": links_notice(&unresolved)}))
        }
        "PostToolUse" if value["error"].as_str().unwrap_or_default().is_empty() => {
            let path = project_file(value)?;
            let error = project_error(&path)?;
            Some(json!({"overwriteResult": format!(
                "Wrote {path}. Vendetta: this vendetta.toml does not check: {error}"
            )}))
        }
        _ => None,
    }
}

fn system_message(text: &str) -> Value {
    json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]})
}

/// A call to the worker this hook's agent runs under.
fn worker(method: &str, arguments: Value) -> Option<Value> {
    let socket = vendetta_protocol::socket_path().ok()?;
    let client = vendetta_protocol::Client::connect(&socket, "agy-hook").ok()?;
    client.call_timeout(method, arguments, WORKER_LIMIT).ok()
}

/// The owner's workflows for this agent: their digest and text.
fn workflows() -> Option<(String, String)> {
    let answer = worker("agent_instructions", json!({}))?;
    let digest = answer["digest"].as_str()?.to_owned();
    let text = answer["text"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_owned();
    Some((digest, text))
}

fn given(value: &Value) -> Option<String> {
    let folder = value["artifactDirectoryPath"].as_str()?;
    std::fs::read_to_string(Path::new(folder).join(GIVEN))
        .ok()
        .map(|digest| digest.trim().to_owned())
}

fn remember(value: &Value, digest: &str) {
    let Some(folder) = value["artifactDirectoryPath"].as_str() else {
        return;
    };
    let path = Path::new(folder).join(GIVEN);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, digest);
}

/// The conversation's last model reply with text, from its transcript's tail.
pub fn last_reply(transcript: &Path) -> Option<String> {
    let mut file = std::fs::File::open(transcript).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .ok()?;
    let mut tail = String::new();
    file.take(TAIL).read_to_string(&mut tail).ok()?;
    tail.lines().rev().find_map(|line| {
        let record: Value = serde_json::from_str(line).ok()?;
        if record["type"] == "USER_INPUT" {
            return Some(None);
        }
        (record["type"] == "PLANNER_RESPONSE")
            .then(|| {
                record["content"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty())
            })
            .flatten()
            .map(|text| Some(text.to_owned()))
    })?
}

/// How much of a transcript's end is read back for its last prompt, in
/// chunks, never twice.
const PROMPT_CHUNK: usize = 256 * 1024;

/// The id of the conversation's current turn: its last explicit prompt's
/// step, as `Agy::turn_event` names it, read back from the transcript's end.
/// None when a record that ends a turn (a final reply, a cancelled step) comes
/// after it, as when background work or a timer woke the agent with no prompt
/// of the owner's, or when it is past `TASKS_TAIL`: no id, never an old one.
pub fn last_prompt(transcript: &Path) -> Option<String> {
    let mut file = std::fs::File::open(transcript).ok()?;
    let length = file.metadata().ok()?.len();
    let floor = length.saturating_sub(TASKS_TAIL);
    let mut end = length;
    // The start of the line a chunk cut, read with the chunk before it.
    let mut carried: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; PROMPT_CHUNK];
    while end > floor {
        let start = end.saturating_sub(PROMPT_CHUNK as u64).max(floor);
        let size = (end - start) as usize;
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut chunk[..size]).ok()?;
        let mut data = chunk[..size].to_vec();
        data.append(&mut carried);
        let mut lines = data.split(|byte| *byte == b'\n');
        // The first line is whole only at the file's start.
        let first = lines.next()?;
        let rest: Vec<&[u8]> = lines.collect();
        for line in rest.into_iter().rev() {
            match classify(line) {
                Some(found) => return found,
                None => continue,
            }
        }
        if start == 0 {
            return classify(first).flatten();
        }
        if start == floor {
            // The cut line is past the furthest read: nothing more is known.
            return None;
        }
        carried = first.to_vec();
        end = start;
        // A line longer than the furthest read names no turn.
        if carried.len() > TASKS_TAIL as usize {
            return None;
        }
    }
    None
}

/// What one transcript line says of the turn, read backwards: `Some(Some(id))`
/// the owner's prompt that opened it, `Some(None)` a record that ended one
/// first, `None` neither.
fn classify(line: &[u8]) -> Option<Option<String>> {
    let user = contains(line, b"\"USER_INPUT\"");
    if !user && !contains(line, b"\"PLANNER_RESPONSE\"") && !contains(line, b"\"CANCELED\"") {
        return None;
    }
    let record: Value = serde_json::from_slice(line).ok()?;
    if user {
        return (record["type"] == "USER_INPUT" && record["source"] == "USER_EXPLICIT")
            .then(|| {
                record["step_index"]
                    .as_u64()
                    .map(|step| format!("step-{step}"))
            })
            .flatten()
            .map(Some);
    }
    let final_reply = record["type"] == "PLANNER_RESPONSE"
        && record["status"] == "DONE"
        && record["content"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
        && record["tool_calls"]
            .as_array()
            .is_none_or(|calls| calls.is_empty());
    (final_reply || record["status"] == "CANCELED").then_some(None)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|part| part == needle)
}

/// The reply's `vendetta://` links that open nothing, as the worker finds them.
fn broken_links(reply: &str) -> Vec<(String, String)> {
    if !reply.to_ascii_lowercase().contains("vendetta://") {
        return Vec::new();
    }
    let text: String = reply.chars().take(262_144).collect();
    worker("check_links", json!({"text": text}))
        .and_then(|answer| answer["unresolved"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            Some((
                item["link"].as_str()?.to_owned(),
                item["reason"].as_str()?.to_owned(),
            ))
        })
        .take(32)
        .collect()
}

/// What the agent is told of them; begins as `LINKS_NOTICE` does.
pub fn links_notice(unresolved: &[(String, String)]) -> String {
    let mut text = format!("{}\n", vendetta_harness::native::LINKS_NOTICE);
    for (link, reason) in unresolved {
        text.push_str(&format!("- {link}: {reason}\n"));
    }
    text.push_str("Copy the right ones from what `vendetta agent list`, `messages`, `team`, or `vendetta diff list` print, or drop them, then end your turn with your whole reply again: only your last message reaches the owner.");
    text
}

/// The `vendetta.toml` a tool call wrote, by an absolute path.
fn project_file(value: &Value) -> Option<String> {
    let call = &value["toolCall"];
    let writes = matches!(
        call["name"].as_str()?,
        "write_to_file" | "replace_file_content" | "multi_replace_file_content" | "sed_file"
    );
    if !writes {
        return None;
    }
    let cwd = value["cwd"].as_str().unwrap_or("/");
    call["args"].as_object()?.values().find_map(|argument| {
        let named = argument.as_str()?;
        (named == "vendetta.toml" || named.ends_with("/vendetta.toml")).then(|| {
            if named.starts_with('/') {
                named.to_owned()
            } else {
                Path::new(cwd).join(named).to_string_lossy().into_owned()
            }
        })
    })
}

/// Why that file does not check, as the worker checks one.
fn project_error(path: &str) -> Option<String> {
    worker("check_project_file", json!({"path": path}))?["error"]
        .as_str()
        .map(|error| error.chars().take(4000).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(event: &str, value: Value) -> (State, String) {
        let status = status(event, &value).unwrap();
        (status.state, status.detail)
    }

    #[test]
    fn events_read_as_the_agents_state() {
        assert_eq!(state("SessionStart", json!({})).0, State::Idle);
        assert_eq!(
            state("PreInvocation", json!({"invocationNum": 0})).0,
            State::Running
        );
        assert_eq!(
            state(
                "PreToolUse",
                json!({"toolCall": {"name": "run_command", "args": {"CommandLine": "secret"}}})
            ),
            (State::Running, "Tool: run_command".into())
        );
        assert_eq!(
            state("PreToolUse", json!({"toolCall": {"name": "ask_question"}})).0,
            State::Input
        );
        assert_eq!(state("PostToolUse", json!({})).0, State::Running);
        let stop = |extra: Value| {
            let mut value =
                json!({"terminationReason": "NO_TOOL_CALL", "fullyIdle": true, "error": ""});
            value
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            state("Stop", value)
        };
        assert_eq!(
            stop(json!({})),
            (State::Input, "Turn complete · ready for you".into())
        );
        // Work left running ends the turn all the same; its record names the work.
        assert_eq!(
            stop(json!({"fullyIdle": false})),
            (State::Input, "Turn complete · ready for you".into())
        );
        assert_eq!(
            stop(json!({"terminationReason": "USER_CANCELED"})).0,
            State::Idle
        );
        assert_eq!(
            stop(json!({"terminationReason": "ERROR", "error": "RESOURCE_EXHAUSTED: quota"})).0,
            State::Limited
        );
        assert_eq!(
            stop(json!({"terminationReason": "ERROR", "error": "boom"})).0,
            State::Input
        );
        assert_eq!(stop(json!({CONTINUES: true})).0, State::Running);
        assert!(status("Notification", &json!({})).is_none());
    }

    /// agy 1.5.30's records as a background task starts and ends: the
    /// tool's step names its id, and the system message it wakes the agent
    /// with names it again, finished or canceled.
    #[test]
    fn running_tasks_are_those_started_and_not_ended() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let id = "537a8452-7b66-4777-818d-aaf01222928d";
        let started = |step: u32| {
            json!({"step_index": step, "source": "MODEL", "type": "GENERIC", "status": "RUNNING",
            "content": format!("Created At: 2026-12-14T13:52:14+02:00\nTool is running as a background task with task id: {id}/task-{step}\nTask Description: ./tests/slot --light bash -c 'cd web && bun run test'\nLog output:\n")})
        };
        let ended = |step: u32, how: &str| {
            json!({"step_index": step + 2, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
            "content": format!("The following is a <SYSTEM_MESSAGE> not actually sent by the user.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-14T11:52:55Z sender={id}/task-{step} priority=MESSAGE_PRIORITY_HIGH content=Task id \"{id}/task-{step}\" {how} with result:\nDuration: 41s\n</SYSTEM_MESSAGE>")})
        };
        let write = |lines: &[Value]| {
            let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
            std::fs::write(&path, text).unwrap();
        };
        let ids = || -> Vec<String> {
            running_tasks(&path)
                .into_iter()
                .map(|work| work.id)
                .collect()
        };
        write(&[
            started(96),
            ended(96, "finished"),
            started(182),
            started(348),
        ]);
        assert_eq!(ids(), [format!("{id}/task-182"), format!("{id}/task-348")]);
        write(&[
            started(182),
            started(348),
            ended(182, "was canceled"),
            ended(348, "finished"),
        ]);
        assert!(ids().is_empty());
        assert!(running_tasks(&dir.path().join("missing.jsonl")).is_empty());
        let work = &{
            write(&[started(348)]);
            running_tasks(&path)
        }[0];
        assert_eq!((work.kind, work.serving), (BackgroundKind::Shell, false));
    }

    /// A Stop with work running records that work, so the worker shows the
    /// ended turn running (`background_shown`) and its managers hear it ended.
    #[test]
    fn a_turn_ended_with_work_running_is_shown_running() {
        let value = json!({"hookEventName": "Stop", "terminationReason": "NO_TOOL_CALL", "fullyIdle": false, "error": ""});
        assert!(ended_with_work(&value));
        assert!(!ended_with_work(
            &json!({"hookEventName": "Stop", "terminationReason": "NO_TOOL_CALL", "fullyIdle": true})
        ));
        assert!(!ended_with_work(
            &json!({"hookEventName": "Stop", "terminationReason": "USER_CANCELED", "fullyIdle": false})
        ));
        let status = status("Stop", &value).unwrap();
        let shown = vendetta_harness::status::shown_state(
            status.state,
            false,
            &status.detail,
            &[Background {
                id: "a/task-1".into(),
                kind: BackgroundKind::Shell,
                serving: false,
            }],
        );
        assert_eq!(shown, State::Running);
    }

    #[test]
    fn a_tools_name_is_shown_and_nothing_else() {
        assert_eq!(tool_name("run_command"), "run_command");
        assert_eq!(tool_name("rm -rf /"), "a tool");
        assert_eq!(tool_name(""), "a tool");
    }

    #[test]
    fn a_subagents_events_are_not_the_roots() {
        assert!(root(
            &json!({"conversationId": "a", "rootConversationId": "a"})
        ));
        assert!(root(&json!({"conversationId": "a"})));
        assert!(!root(
            &json!({"conversationId": "b", "rootConversationId": "a"})
        ));
        assert!(!root(&json!({})));
    }

    #[test]
    fn the_last_reply_is_the_current_turns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let lines = [
            json!({"type": "USER_INPUT", "content": "hi"}),
            json!({"type": "PLANNER_RESPONSE", "content": "see vendetta://x"}),
            json!({"type": "PLANNER_RESPONSE", "tool_calls": [{"name": "run_command"}]}),
            json!({"type": "PLANNER_RESPONSE", "content": "done"}),
        ];
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(&path, &text).unwrap();
        assert_eq!(last_reply(&path).as_deref(), Some("done"));
        std::fs::write(
            &path,
            format!(
                "{text}{}\n",
                json!({"type": "USER_INPUT", "content": "again"})
            ),
        )
        .unwrap();
        assert_eq!(last_reply(&path), None);
    }

    #[test]
    fn the_turn_is_the_last_explicit_prompts_step() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let line = |kind: &str, source: &str, step: u64| {
            format!(
                "{}\n",
                json!({"type": kind, "source": source, "step_index": step})
            )
        };
        let user = |step| line("USER_INPUT", "USER_EXPLICIT", step);
        let reply = |step| line("PLANNER_RESPONSE", "MODEL", step);
        std::fs::write(&path, [user(0), reply(1)].concat()).unwrap();
        assert_eq!(last_prompt(&path).as_deref(), Some("step-0"));
        // Another prompt is another turn.
        std::fs::write(&path, [user(0), reply(1), user(4), reply(5)].concat()).unwrap();
        assert_eq!(last_prompt(&path).as_deref(), Some("step-4"));
        // A system's USER_INPUT step mid-turn is no prompt of the owner's.
        std::fs::write(
            &path,
            [user(0), reply(1), line("USER_INPUT", "SYSTEM", 2), reply(3)].concat(),
        )
        .unwrap();
        assert_eq!(last_prompt(&path).as_deref(), Some("step-0"));
        std::fs::write(&path, reply(1)).unwrap();
        assert_eq!(last_prompt(&path), None);
        assert_eq!(last_prompt(&dir.path().join("none")), None);
    }

    #[test]
    fn a_turn_woken_without_a_prompt_of_the_owners_has_no_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let user = format!(
            "{}\n",
            json!({"type": "USER_INPUT", "source": "USER_EXPLICIT", "step_index": 4})
        );
        let record = |value: Value| format!("{value}\n");
        let paused = record(json!({"type": "PLANNER_RESPONSE", "status": "DONE",
            "content": "asking", "tool_calls": [{"name": "ask_question"}]}));
        let done = record(json!({"type": "PLANNER_RESPONSE", "status": "DONE",
            "content": "all done", "tool_calls": []}));
        let woken = record(json!({"type": "SYSTEM_MESSAGE", "content": "Task id \"t\" finished"}));
        // A pause on a question is still the turn.
        std::fs::write(&path, format!("{user}{paused}")).unwrap();
        assert_eq!(last_prompt(&path).as_deref(), Some("step-4"));
        // Its final reply ends it: what wakes the agent next is no prompt.
        std::fs::write(&path, format!("{user}{done}{woken}")).unwrap();
        assert_eq!(last_prompt(&path), None);
        let cancelled = record(json!({"type": "PLANNER_RESPONSE", "status": "CANCELED"}));
        std::fs::write(&path, format!("{user}{cancelled}{woken}")).unwrap();
        assert_eq!(last_prompt(&path), None);
        // The owner's next prompt after it is a turn again.
        let next = user.replace("\"step_index\":4", "\"step_index\":9");
        std::fs::write(&path, format!("{user}{done}{woken}{next}")).unwrap();
        assert_eq!(last_prompt(&path).as_deref(), Some("step-9"));
    }

    #[test]
    fn a_prompt_line_across_a_chunk_boundary_is_found_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let user = format!(
            "{}\n",
            json!({"type": "USER_INPUT", "source": "USER_EXPLICIT", "step_index": 2})
        );
        let filler = format!("{}\n", json!({"type": "TOOL", "content": "x".repeat(1000)}));
        for pad in 0..40 {
            let tail = filler.repeat(PROMPT_CHUNK / filler.len() + 1);
            let text = format!("{}{user}{tail}", "p".repeat(pad * 7).to_string() + "\n");
            std::fs::write(&path, text).unwrap();
            assert_eq!(last_prompt(&path).as_deref(), Some("step-2"), "{pad}");
        }
    }

    #[test]
    fn a_long_turns_prompt_is_found_past_the_first_window() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let filler = format!(
            "{}\n",
            json!({"type": "PLANNER_RESPONSE", "content": "x".repeat(4096)})
        );
        let mut text = format!(
            "{}\n",
            json!({"type": "USER_INPUT", "source": "USER_EXPLICIT", "step_index": 9})
        );
        // Past 256 KiB and 2 MiB of the turn's own records.
        text.push_str(&filler.repeat(600));
        std::fs::write(&path, &text).unwrap();
        assert_eq!(last_prompt(&path).as_deref(), Some("step-9"));
        // Past every window: no id, never another turn's.
        let long =
            format!("{}{}", text.lines().next().unwrap(), "\n").to_string() + &filler.repeat(4_200);
        std::fs::write(&path, long).unwrap();
        assert_eq!(last_prompt(&path), None);
    }

    #[test]
    fn a_written_project_file_is_found_by_its_path() {
        let value = |name: &str, path: &str| json!({"cwd": "/repo", "toolCall": {"name": name, "args": {"TargetFile": path, "CodeContent": "x"}}});
        assert_eq!(
            project_file(&value("write_to_file", "/repo/vendetta.toml")).as_deref(),
            Some("/repo/vendetta.toml")
        );
        assert_eq!(
            project_file(&value("replace_file_content", "vendetta.toml")).as_deref(),
            Some("/repo/vendetta.toml")
        );
        assert_eq!(
            project_file(&value("write_to_file", "/repo/other.toml")),
            None
        );
        assert_eq!(
            project_file(&value("view_file", "/repo/vendetta.toml")),
            None
        );
    }

    #[test]
    fn the_links_notice_sends_the_reply_back() {
        let notice = links_notice(&[("vendetta://x".into(), "no such agent".into())]);
        assert!(vendetta_harness::native::sends_back(&notice));
        assert!(notice.contains("- vendetta://x: no such agent"));
    }
}
