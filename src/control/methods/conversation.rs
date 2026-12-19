//! Talking to an agent: its messages, progress, questions, approvals, prompts, and interrupts.

use super::*;
use vendetta_protocol::rpc::control::{
    AgentPlace, Caller, CallerIdentity, Flagged, NotifyReply, WorkTree,
};
use vendetta_protocol::rpc::conversation::{
    AgentApproval, AgentDialog, AgentHistory, AgentMessage, AgentMessages, AgentPlan,
    AgentProgress, AgentQuestion, AgentTodos, AgentTool, AnswerAgentApproval, AnswerAgentDialog,
    AnswerAgentQuestion, ApprovalAnswered, CancelPrompt, Cancelled, ChoiceApplied, ChoiceSet,
    DialogAnswered, FinalText, InterruptAgent, Interrupted, Plan, PlanSet, PrepareAgentMessages,
    Prepared, QuestionAnswered, ReadAgentApproval, ReadAgentDialog, ReadAgentHistory,
    ReadAgentMessages, ReadAgentProgress, ReadAgentQuestion, ReadAgentTodos, ReadAgentTool,
    ReadFinal, RecordPrompt, Recorded, Refused, SendMessage, SendRefusal, Sent, SetAgentChoice,
    SetAgentPlan,
};

pub(super) const METHODS: &[Method] = &[
    ("read_final", read_final),
    ("read_agent_history", read_agent_history),
    ("prepare_agent_messages", prepare_agent_messages),
    ("read_agent_messages", read_agent_messages),
    ("read_agent_file_image", read_agent_file),
    ("read_agent_file", read_agent_file_piece),
    ("read_agent_page", read_agent_file),
    ("read_agent_progress", read_agent_progress),
    ("read_agent_tool", read_agent_tool),
    ("read_agent_todos", read_agent_todos),
    ("set_agent_plan", set_agent_plan),
    ("agent_plan", agent_plan),
    ("read_agent_question", read_agent_question),
    ("read_agent_approval", read_agent_approval),
    ("read_agent_dialog", read_agent_dialog),
    ("answer_agent_dialog", answer_agent_dialog),
    ("answer_agent_approval", answer_agent_approval),
    ("answer_agent_question", answer_agent_question),
    ("send_message", send_message),
    ("set_agent_choice", set_agent_choice),
    ("interrupt_agent", interrupt_agent),
    ("record_prompt", record_prompt),
    ("cancel_prompt", cancel_prompt),
    ("notify_reply", notify_reply),
    ("acknowledge_members", acknowledge_members),
    ("caller_identity", caller_identity),
    ("agent_place", agent_place),
];

/// What chats and the apps read beside the agent calls.
fn read_final(_control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadFinal = serde_json::from_value(arguments)?;
    Ok(serde_json::to_value(FinalText {
        text: transcripts::read_final(&args.reference)?,
    })?)
}

fn read_agent_history(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentHistory = serde_json::from_value(arguments)?;
    let (provider, session_id, conversation, hint) = control.message_target(&args.id)?;
    let entries = transcripts::history_of(
        &provider,
        &session_id,
        hint.as_deref(),
        args.limit.unwrap_or(transcripts::MAX_HISTORY_ENTRIES),
        transcripts::HistoryContent {
            responses: args.responses,
            reasoning: args.reasoning,
            hidden: args.hidden,
        },
    )?;
    control.read_by_manager(
        &conversation,
        entries
            .iter()
            .flatten()
            .filter_map(|entry| entry.anchor.clone()),
    );
    Ok(serde_json::to_value(AgentHistory {
        supported: entries.is_some(),
        messages: entries
            .unwrap_or_default()
            .into_iter()
            .map(transcripts::HistoryEntry::shown)
            .collect(),
    })?)
}

fn prepare_agent_messages(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: PrepareAgentMessages = serde_json::from_value(arguments)?;
    control.prompt_preflight(&args.id, true, false)?;
    let (provider, session_id, conversation, hint) = control.message_target(&args.id)?;
    let cursor =
        transcripts::prepare_input(&provider, &session_id, &conversation, hint.as_deref())?;
    control.resolve(&args.id)?;
    Ok(serde_json::to_value(Prepared {
        id: args.id,
        cursor,
    })?)
}

fn read_agent_messages(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentMessages = serde_json::from_value(arguments)?;
    let (provider, session_id, conversation, hint) = control.message_target(&args.id)?;
    // From its process's start, by this worker's clock, as the agent's own
    // transcript is timed: a chat opened for its launch misses no first reply.
    let since_ms = args
        .since_start
        .then(|| control.agents.get(&args.id))
        .flatten()
        .and_then(|identity| vendetta_protocol::process::started_ms(&identity.start));
    let result = transcripts::read(
        &provider,
        &session_id,
        &conversation,
        hint.as_deref(),
        args.cursor.as_deref(),
        since_ms,
    )?;
    if let Some(path) = &result.path {
        control
            .transcript_paths
            .insert(args.id.clone(), path.clone());
    }
    control.read_by_manager(
        &conversation,
        result
            .messages
            .iter()
            .map(|message| vendetta_protocol::reference::reply_anchor(&message.text)),
    );
    let mut messages: Vec<AgentMessage> = result
        .messages
        .iter()
        .map(|message| AgentMessage {
            id: message.id.clone(),
            text: message.text.clone(),
            schedule_run: message.schedule_run.clone(),
            images: message.images.clone(),
            image_refs: message.image_refs.clone(),
            final_reference: message.final_reference.clone(),
            images_error: None,
        })
        .collect();
    let local_root = result.local_root.clone();
    if vendetta_base::settings::sandboxes::inside() || args.load_images {
        // In a sandbox, its own images go out as bytes: the host
        // never opens a path of the sandbox's. So do they for a reader away
        // from this disk (another worker, the coordinator's app).
        let cwd = control
            .resolve_recent(&args.id)
            .map(|(_, agent)| agent.cwd)
            .unwrap_or_default();
        for (shown, message) in messages.iter_mut().zip(&result.messages) {
            if message.image_refs.is_empty() {
                continue;
            }
            shown.image_refs.clear();
            match vendetta_people::people::sandboxes::inside::load_references(
                &message.image_refs,
                &message.images,
                &cwd,
                local_root.as_deref(),
            ) {
                Ok(loaded) => shown.images.extend(loaded),
                Err(error) => shown.images_error = Some(format!("{error:#}")),
            }
        }
    }
    Ok(serde_json::to_value(AgentMessages {
        id: args.id,
        cursor: result.cursor,
        messages,
        supported: result.supported,
        has_more: result.has_more,
        reset: result.reset,
        untrusted: true,
        local_root,
    })?)
}

fn read_agent_file(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    use vendetta_protocol::rpc::people as wire;
    let inside = vendetta_base::settings::sandboxes::inside();
    if name == "read_agent_file_image" {
        // A host agent's file, for a reader away from this disk: messaging on
        // another worker or the coordinator's app (`/photo PATH`). The owner
        // and the plugins this worker supervises, or another worker over the
        // coordinator's link, which checked its own caller.
        if !inside && !control.is_coordinator_link() {
            control.require_owner(name)?;
        }
        let args: wire::ReadAgentFileImage = serde_json::from_value(arguments)?;
        control.resolve_recent(&args.id)?;
        control.still(&args.id)?;
        let image = vendetta_people::people::sandboxes::inside::file_image(&args.path)?;
        Ok(serde_json::to_value(wire::AgentFileImage {
            id: args.id,
            image,
        })?)
    } else {
        ensure!(inside, "{name} is for a sandbox agent");
        let args: wire::ReadAgentPage = serde_json::from_value(arguments)?;
        control.resolve_recent(&args.id)?;
        control.still(&args.id)?;
        let data = vendetta_people::people::sandboxes::inside::page(&args.page)?;
        Ok(serde_json::to_value(wire::AgentPage {
            id: args.id,
            page: args.page,
            data,
        })?)
    }
}

fn read_agent_file_piece(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::fs::MetadataExt;
    use vendetta_media::video::{Linked, Refusal};
    use vendetta_protocol::rpc::people as wire;

    let inside = vendetta_base::settings::sandboxes::inside();
    ensure!(
        !inside,
        "sandbox_unsupported: A sandbox agent's files stay in the project sandbox"
    );
    if control.is_coordinator_link() {
        ensure!(
            control.is_linked_owner(),
            "owner_only: {name} is only for the owner's workers"
        );
    } else {
        control.require_owner(name)?;
    }
    let args: wire::ReadAgentFile = serde_json::from_value(arguments)?;
    ensure!(
        control.sandbox_handles().get(&args.id).is_none(),
        "sandbox_unsupported: A sandbox agent's files stay in the project sandbox"
    );
    let (_, agent) = control.resolve_recent(&args.id)?;
    control.still(&args.id)?;
    ensure!(!args.anchor.is_empty(), "Name the reply by its anchor");
    let path = std::path::Path::new(&args.path);
    ensure!(path.is_absolute(), "Name the file by its absolute path");
    ensure!(
        !path.components().any(|component| matches!(
            component,
            std::path::Component::CurDir | std::path::Component::ParentDir
        )),
        "Name the file cleanly without . or .."
    );
    let normalized = vendetta_media::video::normalize_path(path);
    let kind = resolve_reply_link_kind(
        control,
        &args.id,
        &agent.cwd,
        &args.anchor,
        args.message_id.as_deref(),
        args.cursor.as_deref(),
        &normalized,
    )?;

    let refuse = |size: u64, refusal: Refusal| -> Result<Value> {
        Ok(serde_json::to_value(wire::AgentFile {
            id: args.id.clone(),
            size,
            offset: args.offset,
            data: String::new(),
            stamp: None,
            refusal: Some(refusal.code().into()),
        })?)
    };

    let (mut file, before) = match vendetta_media::video::open_raw(&normalized) {
        Ok(opened) => opened,
        Err(refusal) => return refuse(0, refusal),
    };
    let size = before.len();
    let (kind_limit, kind_over) = match kind {
        Linked::File => (vendetta_media::file::MAX_FILE_BYTES, Refusal::FileTooLarge),
        Linked::Video | Linked::Audio => {
            (vendetta_media::video::MAX_VIDEO_BYTES, Refusal::TooLarge)
        }
        Linked::Subtitles => (
            vendetta_media::subtitles::MAX_BYTES as u64,
            Refusal::FileTooLarge,
        ),
    };
    if size > kind_limit {
        return refuse(size, kind_over);
    }
    if args.max_bytes.is_some_and(|limit| size > limit) {
        return refuse(size, Refusal::TooLargeHere);
    }
    let stamp = |meta: &std::fs::Metadata| {
        format!(
            "{}:{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec()
        )
    };
    let initial = stamp(&before);
    if args
        .stamp
        .as_deref()
        .is_some_and(|expected| expected != initial)
    {
        return refuse(size, Refusal::Unreadable);
    }
    if let Err(refusal) = probe_linked_file(kind, &normalized, &mut file, size) {
        return refuse(size, refusal);
    }
    ensure!(args.offset <= size, "Offset past end of file");
    if file.seek(SeekFrom::Start(args.offset)).is_err() {
        return refuse(size, Refusal::Unreadable);
    }
    let want = ((size - args.offset) as usize).min(wire::MAX_STAGED_PIECE);
    let mut piece = vec![0u8; want];
    if file.read_exact(&mut piece).is_err() {
        return refuse(size, Refusal::Unreadable);
    }
    let Ok(after) = file.metadata() else {
        return refuse(size, Refusal::Unreadable);
    };
    if stamp(&after) != initial {
        return refuse(size, Refusal::Unreadable);
    }
    Ok(serde_json::to_value(wire::AgentFile {
        id: args.id,
        size,
        offset: args.offset,
        data: STANDARD.encode(&piece),
        stamp: Some(initial),
        refusal: None,
    })?)
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct ReplyLinksKey {
    provider: String,
    session_id: String,
    conversation: String,
    cwd: String,
    anchor: String,
}

struct CachedReplyLinks {
    cached_at: std::time::Instant,
    links: Vec<(std::path::PathBuf, vendetta_media::video::Linked)>,
}

const REPLY_LINKS_TTL: std::time::Duration = std::time::Duration::from_secs(300);
const MAX_CACHED_REPLY_LINKS: usize = 32;

vendetta_instance::instance_local! {
    static REPLY_LINKS_CACHE: std::sync::Mutex<HashMap<ReplyLinksKey, CachedReplyLinks>> =
        std::sync::Mutex::new(HashMap::new());
}

#[cfg(test)]
pub(super) static REPLY_LINK_LOOKUPS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn resolve_reply_link_kind(
    control: &mut Control,
    id: &str,
    cwd: &str,
    anchor: &str,
    message_id: Option<&str>,
    cursor: Option<&str>,
    requested: &std::path::Path,
) -> Result<vendetta_media::video::Linked> {
    let (provider, session_id, conversation, hint) = control.message_target(id)?;
    let key = ReplyLinksKey {
        provider: provider.clone(),
        session_id: session_id.clone(),
        conversation: conversation.clone(),
        cwd: cwd.to_owned(),
        anchor: anchor.to_owned(),
    };
    let now = std::time::Instant::now();
    {
        let mut cache = REPLY_LINKS_CACHE.lock().unwrap();
        cache.retain(|_, entry| now.duration_since(entry.cached_at) < REPLY_LINKS_TTL);
        if let Some(entry) = cache.get(&key) {
            return entry
                .links
                .iter()
                .find(|(path, _)| path == requested)
                .map(|(_, kind)| *kind)
                .context("not_linked: path is not linked in the referenced reply");
        }
    }
    #[cfg(test)]
    REPLY_LINK_LOOKUPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let reply = matching_reply_text(
        &provider,
        &session_id,
        &conversation,
        hint.as_deref(),
        anchor,
        message_id,
        cursor,
    )?
    .context("not_linked: reply not found in this agent's transcript")?;
    let links = extract_reply_links(&reply, cwd);
    let matched = links
        .iter()
        .find(|(path, _)| path == requested)
        .map(|(_, kind)| *kind);
    let mut cache = REPLY_LINKS_CACHE.lock().unwrap();
    if cache.len() >= MAX_CACHED_REPLY_LINKS
        && let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, entry)| entry.cached_at)
            .map(|(entry_key, _)| entry_key.clone())
    {
        cache.remove(&oldest);
    }
    cache.insert(
        key,
        CachedReplyLinks {
            cached_at: std::time::Instant::now(),
            links,
        },
    );
    matched.context("not_linked: path is not linked in the referenced reply")
}

fn matching_reply_text(
    provider: &str,
    session_id: &str,
    conversation: &str,
    hint: Option<&std::path::Path>,
    anchor: &str,
    message_id: Option<&str>,
    cursor: Option<&str>,
) -> Result<Option<String>> {
    const MAX_REPLY_TEXT: usize = 256 * 1024;
    let matches = |text: &str, msg_id: Option<&str>| {
        if vendetta_protocol::reference::reply_anchor(text) == anchor {
            return true;
        }
        message_id.is_some()
            && message_id == msg_id
            && text.len() > MAX_REPLY_TEXT
            && {
                let mut cut = text.to_owned();
                let said = format!(
                    "\n\n_Cut here: the reply was {} KiB, past the {} KiB a reply carries; the rest is in the agent's terminal._",
                    cut.len().div_ceil(1024),
                    MAX_REPLY_TEXT / 1024
                );
                let mut end = MAX_REPLY_TEXT.saturating_sub(said.len());
                while !cut.is_char_boundary(end) {
                    end -= 1;
                }
                cut.truncate(end);
                cut.push_str(&said);
                vendetta_protocol::reference::reply_anchor(&cut) == anchor
            }
    };
    if let Some(cursor) = cursor {
        let read = transcripts::read(provider, session_id, conversation, hint, Some(cursor), None)?;
        if let Some(found) = read.messages.into_iter().find(|message| {
            (message.final_reference.is_some() || message.id.starts_with("vendetta-part:"))
                && matches(&message.text, Some(&message.id))
        }) {
            return Ok(Some(found.text));
        }
    }
    if let Some(entries) = transcripts::history_of(
        provider,
        session_id,
        hint,
        transcripts::MAX_HISTORY_ENTRIES,
        transcripts::HistoryContent::default(),
    )? && let Some(found) = entries.into_iter().rev().find(|entry| {
        !entry.owner
            && !entry.response
            && entry.anchor.is_some()
            && (entry.anchor.as_deref() == Some(anchor) || matches(&entry.text, None))
    }) {
        return Ok(Some(found.text));
    }
    Ok(None)
}

fn extract_reply_links(
    reply: &str,
    cwd: &str,
) -> Vec<(std::path::PathBuf, vendetta_media::video::Linked)> {
    let base = (!cwd.is_empty()).then(|| std::path::Path::new(cwd));
    let mut links = Vec::new();
    for reference in vendetta_media::video::media_references(reply) {
        let Some((kind, path)) = vendetta_media::video::media_reference_path(&reference.target)
        else {
            continue;
        };
        let resolved = if path.is_absolute() {
            path
        } else if let Some(base) = base {
            base.join(path)
        } else {
            continue;
        };
        links.push((vendetta_media::video::normalize_path(&resolved), kind));
    }
    links
}

fn probe_linked_file(
    kind: vendetta_media::video::Linked,
    path: &std::path::Path,
    file: &mut std::fs::File,
    size: u64,
) -> std::result::Result<(), vendetta_media::video::Refusal> {
    use std::io::{Read, Seek, SeekFrom};
    use vendetta_media::video::{Linked, Refusal};
    match kind {
        Linked::File => vendetta_media::file::probe(path, file, size)
            .map(|_| ())
            .map_err(|_| Refusal::UnsupportedFile),
        Linked::Audio => vendetta_media::video::probe_linked(Linked::Audio, file, size)
            .map(|_| ())
            .map_err(|_| Refusal::UnsupportedAudio),
        Linked::Video => {
            if vendetta_media::video::probe_linked(Linked::Video, file, size).is_ok() {
                return Ok(());
            }
            if file.seek(SeekFrom::Start(0)).is_err() {
                return Err(Refusal::Unreadable);
            }
            let mut head = [0u8; 16];
            let n = file.read(&mut head).map_err(|_| Refusal::Unreadable)?;
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            let container_ok = match ext.as_deref() {
                Some("mp4" | "m4v" | "mov") => n >= 8 && &head[4..8] == b"ftyp",
                Some("webm" | "mkv") => n >= 4 && head[..4] == [0x1a, 0x45, 0xdf, 0xa3],
                Some("avi") => n >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"AVI ",
                _ => false,
            };
            if container_ok {
                Ok(())
            } else {
                Err(Refusal::Unsupported)
            }
        }
        Linked::Subtitles => {
            if size > vendetta_media::subtitles::MAX_BYTES as u64 {
                return Err(Refusal::FileTooLarge);
            }
            if file.seek(SeekFrom::Start(0)).is_err() {
                return Err(Refusal::Unreadable);
            }
            let mut raw = Vec::with_capacity(size as usize);
            file.read_to_end(&mut raw)
                .map_err(|_| Refusal::Unreadable)?;
            let vtt = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("vtt"));
            if vendetta_media::subtitles::parse(&raw, vtt, u32::MAX).is_ok() {
                Ok(())
            } else {
                Err(Refusal::UnsupportedFile)
            }
        }
    }
}

/// One tool call of a conversation in full: its input and, once written, its
/// result, read from the transcript. The conversation's live agent, else a
/// history entry this connection lists; none otherwise.
fn read_agent_tool(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentTool = serde_json::from_value(arguments)?;
    ensure!(
        !args.conversation_key.is_empty()
            && args.conversation_key.len() <= 512
            && !args.key.is_empty()
            && args.key.len() <= 32
            && args.key.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        "Invalid conversation or tool key"
    );
    let id = control.live_handle(&args.conversation_key).or_else(|| {
        control
            .archives
            .iter()
            .find(|(_, entry)| {
                conversation_key(
                    &entry.boot,
                    &entry.provider,
                    entry.pid,
                    &entry.process_start,
                    &entry.session_id,
                ) == args.conversation_key
            })
            .map(|(id, _)| id.clone())
    });
    let detail = match id {
        Some(id) => {
            let (provider, session_id, conversation, hint) = control.message_target(&id)?;
            transcripts::read_tool_detail(
                &provider,
                &session_id,
                &conversation,
                hint.as_deref(),
                &args.key,
            )?
        }
        None => None,
    };
    Ok(serde_json::to_value(AgentTool { detail })?)
}

fn read_agent_progress(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentProgress = serde_json::from_value(arguments)?;
    let (provider, session_id, conversation, hint) = control.message_target(&args.id)?;
    let result = transcripts::read_progress(
        &provider,
        &session_id,
        &conversation,
        hint.as_deref(),
        args.cursor.as_deref(),
        args.from_turn_start,
        args.content,
    )?;
    if let Some(path) = result.path {
        control.transcript_paths.insert(args.id.clone(), path);
    }
    let mut tools = result.tools;
    // Codex's sub-agents are in its own records, which its harness reads.
    let mut subagents = result.subagents;
    // A native bridge's live sub-agents run apart from its transcript: Claude's
    // Mod tells them and their calls, omp's extension its task jobs. Progress
    // never waits on them, nor on a fresh scan: the exchange checks the
    // process itself.
    let capabilities = vendetta_agents::agents::harness::capabilities(&provider);
    if (capabilities.has_mod || capabilities.native_reports)
        && let Ok((_, agent)) = control.resolve_recent(&args.id)
        && let Some(identity) = control.agents.get(&args.id)
    {
        let (calls, listed) =
            vendetta_agents::agents::interactive::read_tools(&agent, &identity.start)
                .unwrap_or_default();
        if capabilities.has_mod {
            tools = transcripts::with_subagent_tools(tools, calls);
        }
        subagents.extend(listed);
    }
    subagents.truncate(vendetta_harness::native::MAX_SUBAGENTS);
    Ok(serde_json::to_value(AgentProgress {
        id: args.id,
        supported: result.supported,
        cursor: result.cursor,
        text: result.text,
        tools,
        subagents,
        edits: result.edits,
        turn_id: result.turn_id,
        schedule_run: result.schedule_run,
        reset: result.reset,
    })?)
}

/// The agent's todos: the plan it set itself, unless its harness reported a
/// newer list, else the harness's.
fn read_agent_todos(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentTodos = serde_json::from_value(arguments)?;
    Ok(serde_json::to_value(todos(control, args.id)?)?)
}

fn todos(control: &mut Control, id: String) -> Result<AgentTodos> {
    let args = ReadAgentTodos { id };
    let (_, agent) = control.resolve_recent(&args.id)?;
    let identity = control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .clone();
    let harness = vendetta_agents::agents::interactive::read_todos(&agent, &identity.start);
    control.still(&args.id)?;
    let (conversation, process) = plan_keys(&identity);
    let (supported, todos) =
        vendetta_agents::agents::plans::shown(&conversation, &process, harness)?;
    Ok(AgentTodos {
        id: args.id,
        supported,
        todos,
    })
}

/// A plan's conversation and the process that holds it.
fn plan_keys(identity: &Identity) -> (String, String) {
    let provider = &identity.provider;
    (
        conversation_key(
            &identity.boot,
            provider,
            identity.pid,
            &identity.start,
            &identity.session_id,
        ),
        process_key(&identity.boot, provider, identity.pid, &identity.start),
    )
}

/// The calling agent's listing handle; refused for any other caller.
fn calling_handle(control: &mut Control) -> Result<(String, String)> {
    let entry = control
        .calling_agent()
        .context("Only an agent has a plan of its own; the caller is not one")?;
    let id = entry["id"].as_str().context("Agent handle unavailable")?;
    let conversation = entry["conversation_key"]
        .as_str()
        .context("Agent conversation unavailable")?;
    Ok((id.to_owned(), conversation.to_owned()))
}

/// Sets the calling agent's own plan, kept in memory while its process runs
/// that conversation, and shown as its todos until its harness reports a
/// newer list.
fn set_agent_plan(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: SetAgentPlan = serde_json::from_value(arguments)?;
    if let Some(todos) = &args.todos {
        todos.validate()?;
    }
    let (id, conversation) = calling_handle(control)?;
    let (_, agent) = control.resolve_recent(&id)?;
    let identity = control
        .agents
        .get(&id)
        .context("Agent identity unavailable")?
        .clone();
    let harness = vendetta_agents::agents::interactive::read_todos(&agent, &identity.start)
        .ok()
        .map(|(_, todos)| todos);
    let (_, process) = plan_keys(&identity);
    let todos = args.todos.filter(|todos| !todos.is_empty());
    vendetta_agents::agents::plans::set(&conversation, &process, todos.clone(), harness, |key| {
        vendetta_protocol::process_identity(key)
            .is_some_and(|(_, _, pid, start)| discovery::process_start(pid) == start)
    });
    Ok(serde_json::to_value(PlanSet {
        conversation_key: conversation,
        todos,
    })?)
}

/// The calling agent's todos as clients show them.
fn agent_plan(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let _: AgentPlan = serde_json::from_value(arguments)?;
    let (id, conversation) = calling_handle(control)?;
    let shown = todos(control, id)?;
    Ok(serde_json::to_value(Plan {
        conversation_key: conversation,
        supported: shown.supported,
        todos: shown.todos,
    })?)
}

fn read_agent_question(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentQuestion = serde_json::from_value(arguments)?;
    let (_, agent) = control.resolve_recent(&args.id)?;
    let start = &control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .start;
    let inspection = vendetta_agents::agents::interactive::inspect(&agent, start)?;
    control.still(&args.id)?;
    let images_supported = inspection
        .as_ref()
        .is_some_and(|inspection| inspection.images_supported);
    Ok(serde_json::to_value(AgentQuestion {
        id: args.id,
        question_pending: agent.question_pending,
        question: inspection.and_then(|inspection| inspection.question),
        images_supported,
    })?)
}

/// The main loop's permission dialog a natively bridged agent has open,
/// which the owner can answer from the app.
fn read_agent_approval(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentApproval = serde_json::from_value(arguments)?;
    let (_, agent) = control.resolve(&args.id)?;
    let start = control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .start
        .clone();
    let approval = if agent.state == State::Approval {
        vendetta_agents::agents::interactive::read_approval(&agent, &start)?
    } else {
        None
    };
    Ok(serde_json::to_value(AgentApproval {
        id: args.id,
        approval,
    })?)
}

/// A dialog a Mod-bridged agent waits on in its terminal that its bridge did
/// not raise (Claude's own confirmations, an MCP server's request), for the
/// owner to read: `{id, dialog}`, `dialog` null when none is open. Its
/// `answer` says how the owner can answer it from an app, absent where only
/// the terminal can: an agent in no tmux pane, or a dialog typed into once.
fn read_agent_dialog(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: ReadAgentDialog = serde_json::from_value(arguments)?;
    let (pane, agent) = control.resolve(&args.id)?;
    let start = control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .start
        .clone();
    // A harness with no Mod tells of none: its screen alone shows one.
    let bridged = vendetta_agents::agents::harness::capabilities(agent.provider.as_str()).has_mod;
    // A permission prompt stays the terminal's, as it was. A harness whose
    // messages go natively (omp) is held only by what typed input meets.
    let typed = args.screen
        || !vendetta_agents::agents::interactive::inspect(&agent, &start)
            .ok()
            .flatten()
            .is_some_and(|inspection| inspection.text_supported);
    let open = if bridged {
        agent.state == State::Input
    } else {
        agent.state != State::Approval && typed
    };
    let dialog = if open && !agent.question_pending {
        vendetta_agents::agents::dialogs::open_dialog(
            &agent,
            &start,
            pane.as_ref(),
            &*control.terminals,
        )?
        .map(|dialog| {
            vendetta_agents::agents::dialogs::shown(
                dialog,
                &agent,
                pane.as_ref(),
                &*control.terminals,
            )
        })
    } else {
        None
    };
    Ok(serde_json::to_value(AgentDialog {
        id: args.id,
        dialog,
    })?)
}

/// The owner's answer to that dialog, from an app device through the
/// supervised plugin serving it or the chooser: never an agent's, the
/// Master's, or a schedule's. `answered` once its Mod saw it closed;
/// `rejected`, with a `reason`, when nothing was typed; neither when it was
/// typed and the dialog stayed open (`not_closed`), the terminal's from then.
fn answer_agent_dialog(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    control.require_owner(name)?;
    let args: AnswerAgentDialog = serde_json::from_value(arguments)?;
    let answered = |answered: bool, rejected: bool, reason: Option<&str>| {
        Ok(serde_json::to_value(DialogAnswered {
            id: args.id.clone(),
            answered,
            rejected,
            reason: reason.map(str::to_owned),
        })?)
    };
    let refused = |reason: &str| answered(false, true, Some(reason));
    let choice = match (args.option, args.text.clone()) {
        (Some(index), None) => vendetta_harness::native::DialogChoice::Option(index),
        (None, Some(text)) => vendetta_harness::native::DialogChoice::Text(text),
        _ => return refused("invalid_answer"),
    };
    let Ok((pane, agent)) = control.controllable(&args.id) else {
        return refused("unavailable");
    };
    let bridged = vendetta_agents::agents::harness::capabilities(agent.provider.as_str()).has_mod;
    if (bridged && agent.state != State::Input)
        || (!bridged && agent.state == State::Approval)
        || agent.question_pending
    {
        return refused("closed");
    }
    let start = control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .start
        .clone();
    use vendetta_agents::agents::dialogs::{Outcome, answer};
    match answer(
        &agent,
        &start,
        pane.as_ref(),
        &*control.terminals,
        &args.dialog_id,
        &choice,
    )? {
        Outcome::Answered => answered(true, false, None),
        Outcome::Refused(reason) => refused(reason),
        Outcome::NotClosed => answered(false, false, Some("not_closed")),
        Outcome::Left => answered(false, false, Some("left")),
    }
}

/// The owner's answer to that dialog, from the chooser or an app device
/// through the supervised plugin serving it: never an agent's, the Master's,
/// or a schedule's.
fn answer_agent_approval(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    control.require_owner(name)?;
    let args: AnswerAgentApproval = serde_json::from_value(arguments)?;
    let refused = |reason: &str| {
        Ok(serde_json::to_value(ApprovalAnswered {
            id: args.id.clone(),
            rejected: true,
            reason: Some(reason.to_owned()),
            ..ApprovalAnswered::default()
        })?)
    };
    let Ok((_, agent)) = control.resolve(&args.id) else {
        return refused("exited");
    };
    if agent.state != State::Approval {
        return refused("closed");
    }
    let start = control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .start
        .clone();
    match vendetta_agents::agents::interactive::approve(
        &agent,
        &start,
        &args.approval_id,
        args.allow,
    ) {
        Ok(()) => Ok(serde_json::to_value(ApprovalAnswered {
            id: args.id.clone(),
            answered: true,
            allow: Some(args.allow),
            ..ApprovalAnswered::default()
        })?),
        Err(error) if vendetta_agents::agents::interactive::rejected(&error) => refused(
            vendetta_agents::agents::interactive::refusal_of(&error)
                .map_or("unreachable", |why| why.code()),
        ),
        Err(error) => Err(error),
    }
}

fn answer_agent_question(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: AnswerAgentQuestion = serde_json::from_value(arguments)?;
    let refused = |reason: &str| {
        Ok(serde_json::to_value(QuestionAnswered {
            id: args.id.clone(),
            submitted: false,
            rejected: true,
            reason: Some(reason.to_owned()),
        })?)
    };
    let (_, agent) = match control.writable(&args.id, false) {
        Ok(target) => target,
        Err(_) if control.resolve(&args.id).is_err() => return refused("exited"),
        Err(_) => return refused("closed"),
    };
    let start = &control
        .agents
        .get(&args.id)
        .context("Agent identity unavailable")?
        .start;
    match vendetta_agents::agents::interactive::answer(
        &agent,
        start,
        &args.question_id,
        &args.answers,
        args.cancel,
    ) {
        Ok(()) => Ok(serde_json::to_value(QuestionAnswered {
            id: args.id.clone(),
            submitted: true,
            ..QuestionAnswered::default()
        })?),
        Err(error) if vendetta_agents::agents::interactive::rejected(&error) => refused(
            vendetta_agents::agents::interactive::refusal_of(&error)
                .map_or("unreachable", |why| why.code()),
        ),
        Err(error) => Err(error),
    }
}

/// `send_message`: from the owner (their terminal, the app, Telegram,
/// Discord), a read-only panel holding a Mod-bridged agent's terminal is
/// closed with Esc and the message sent then, its receipt naming the panel.
fn send_message(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    let mut typing_lock = None;
    let sent = send_once(control, name, arguments.clone(), &mut typing_lock)?;
    let held = sent["reason"] == serde_json::json!(InputBlockReason::TerminalPrompt);
    if !held || control.require_owner_decision(name).is_err() {
        return Ok(sent);
    }
    let Some(id) = arguments["id"].as_str() else {
        return Ok(sent);
    };
    let Ok((pane, agent)) = control.controllable(id) else {
        return Ok(sent);
    };
    let Some(start) = control
        .agents
        .get(id)
        .map(|identity| identity.start.clone())
    else {
        return Ok(sent);
    };
    let Some(panel) = vendetta_agents::agents::dialogs::close_panel(
        &agent,
        &start,
        pane.as_ref(),
        &*control.terminals,
        Some(&mut typing_lock),
    )?
    else {
        return Ok(sent);
    };
    let mut sent = send_once(control, name, arguments, &mut typing_lock)?;
    sent["closed_panel"] = serde_json::json!(panel);
    Ok(sent)
}

fn send_once(
    control: &mut Control,
    _name: &str,
    arguments: Value,
    typing_lock: &mut Option<vendetta_agents::agents::screen_input::TypingLock>,
) -> Result<Value> {
    let args: SendMessage = serde_json::from_value(arguments)?;
    if let Some(origin) = &args.origin
        && !control.relays_decided_origins()
    {
        claimed_origin(origin)?;
    }
    // An agent quitting a declared agent would only have it resumed,
    // and five quits read as a crash loop: only the owner stops one.
    // From every source but the owner's own clients, schedules included.
    if quits(&args.text)
        && !control.is_owner()
        && let Ok((conversation, process)) = control.identity_keys(&args.id)
        && vendetta_agents::agents::bindings::is_declared(&conversation, &process)
    {
        return Ok(serde_json::to_value(Sent {
            reason: Some(SendRefusal::Other(
                "declared: its project's vendetta.toml keeps it running; only the owner stops it"
                    .into(),
            )),
            ..Sent::refused(&args.id)
        })?);
    }
    let valid_text = vendetta_protocol::text_ok(&args.text, 64 * 1024);
    let ready = if valid_text {
        control.typing_preflight(
            &args.id,
            !args.require_idle,
            args.text.trim_start().starts_with('/'),
            typing_lock,
        )
    } else {
        Err(InputBlockReason::Unavailable)
    };
    // All checks above are read-only. Unlike a failure after submit
    // starts, their rejection cannot leave uncertain terminal input.
    let target = match ready {
        Ok(target) => target,
        Err(reason) => {
            return Ok(serde_json::to_value(Sent {
                reason: Some(SendRefusal::Blocked(reason)),
                ..Sent::refused(&args.id)
            })?);
        }
    };
    let (pane, agent) = control.resolve(&args.id)?;
    let slash = args.text.trim_start().starts_with('/');
    let named = (!slash)
        .then(|| control.naming_for(&args.id, &args.text))
        .flatten();
    // Slash commands run as typed and have no read to wait for, unless a Mod
    // holds one behind its turn (below). A transcript watch starts before the
    // prompt can reach it.
    let tracked = control.prompt_target(&args.id);
    let watch = tracked
        .as_ref()
        .filter(|_| control.prompts.is_some() && !slash)
        .and_then(|target| vendetta_agents::agents::prompts::Watch::transcript(target, &args.text));
    // Only a prompt someone records needs its sender found.
    let tracked = match tracked {
        Some(target) if control.prompts.is_some() || args.origin.is_some() => {
            Some((target, control.prompt_origin(args.origin.clone())))
        }
        _ => None,
    };
    let Some(target) = target else {
        let start = &control
            .agents
            .get(&args.id)
            .context("Agent identity unavailable")?
            .start;
        return match vendetta_agents::agents::interactive::send_text(
            &agent,
            start,
            &args.text,
            args.require_idle,
            named.as_ref().map(|named| &named.naming),
        ) {
            Ok(submitted) => {
                control.prompted(&args.id);
                control.named(named, &agent.provider);
                let mut receipt = Sent::submitted(&args.id);
                // A command its bridge answered itself: its reply is this.
                if let Some(output) = submitted.output {
                    receipt.completed = Some(true);
                    receipt.output = Some(output);
                }
                match submitted.prompt {
                    // A slash command the Mod holds behind its turn waits as a prompt does.
                    Some((command, delivery))
                        if !slash
                            || delivery == vendetta_agents::agents::prompts::Delivery::Waiting =>
                    {
                        control.track_prompt(
                            &mut receipt,
                            tracked,
                            &args.text,
                            delivery,
                            Some(vendetta_agents::agents::prompts::Watch::Bridge { command }),
                        )
                    }
                    Some(_) => {}
                    None if slash => {}
                    None => control.track_prompt(
                        &mut receipt,
                        tracked,
                        &args.text,
                        vendetta_agents::agents::prompts::Delivery::Waiting,
                        watch,
                    ),
                }
                Ok(serde_json::to_value(receipt)?)
            }
            Err(error) if vendetta_agents::agents::interactive::rejected(&error) => {
                // Escape in its terminal: the harness itself dropped the prompt.
                let stopped = vendetta_agents::agents::interactive::inspect(&agent, start)
                    .ok()
                    .flatten()
                    .is_some_and(|inspection| inspection.stopped);
                Ok(serde_json::to_value(Sent {
                    reason: stopped.then_some(SendRefusal::Blocked(InputBlockReason::Stopped)),
                    ..Sent::refused(&args.id)
                })?)
            }
            // A command that opens a panel only its terminal shows: never run.
            Err(error) if error.is::<vendetta_agents::agents::interactive::TerminalOnly>() => {
                Ok(serde_json::to_value(Sent {
                    reason: Some(SendRefusal::Blocked(InputBlockReason::TerminalOnly)),
                    message: Some(error.to_string()),
                    ..Sent::refused(&args.id)
                })?)
            }
            // A slash command whose dialog waits in the terminal.
            Err(error) if error.downcast_ref() == Some(&InputBlockReason::TerminalPrompt) => {
                let reason = InputBlockReason::TerminalPrompt;
                Ok(serde_json::to_value(Sent {
                    reason: Some(SendRefusal::Blocked(reason)),
                    message: Some(reason.message().into()),
                    ..Sent::refused(&args.id)
                })?)
            }
            Err(error) => Err(error),
        };
    };
    // A harness that shows where typed text went confirms it was taken.
    match submit_guarded(
        &agent,
        pane.as_ref(),
        &*control.terminals,
        &*target,
        &args.text,
        typing_lock.as_ref(),
    ) {
        Err(reason) => {
            return Ok(serde_json::to_value(Sent {
                reason: Some(SendRefusal::Blocked(reason)),
                ..Sent::refused(&args.id)
            })?);
        }
        Ok(result) => result?,
    }
    control.prompted(&args.id);
    control.named(named, &agent.provider);
    let mut receipt = Sent::submitted(&args.id);
    if !slash {
        control.track_prompt(
            &mut receipt,
            tracked,
            &args.text,
            vendetta_agents::agents::prompts::Delivery::Waiting,
            watch,
        );
    }
    Ok(serde_json::to_value(receipt)?)
}

/// Captures `before`, refuses `Busy` without typing if `typing_lock` was
/// preempted by an owner Stop right before `target.submit`, marks the active
/// paste across `target.submit`, and confirms the typed input.
pub(super) fn submit_guarded(
    agent: &Agent,
    pane: Option<&vendetta_agents::terminals::terminal::Pane>,
    host: &dyn vendetta_agents::terminals::terminal::Terminal,
    target: &dyn vendetta_agents::terminals::terminal::Input,
    text: &str,
    typing_lock: Option<&vendetta_agents::agents::screen_input::TypingLock>,
) -> std::result::Result<Result<()>, InputBlockReason> {
    submit_guarded_with(
        || vendetta_agents::agents::screen_input::before(agent, pane, host, text),
        target,
        text,
        typing_lock,
        |before| {
            vendetta_agents::agents::screen_input::confirm(
                agent,
                pane,
                host,
                target,
                text,
                before,
                typing_lock,
            )
        },
    )
}

pub(super) fn submit_guarded_with(
    before: impl FnOnce() -> Option<(String, vendetta_harness::native::Typed)>,
    target: &dyn vendetta_agents::terminals::terminal::Input,
    text: &str,
    typing_lock: Option<&vendetta_agents::agents::screen_input::TypingLock>,
    confirm: impl FnOnce(Option<(String, vendetta_harness::native::Typed)>) -> Result<()>,
) -> std::result::Result<Result<()>, InputBlockReason> {
    let before = before();
    if typing_lock.is_some_and(vendetta_agents::agents::screen_input::TypingLock::preempted) {
        return Err(InputBlockReason::Busy);
    }
    let typing = typing_lock.map(vendetta_agents::agents::screen_input::TypingLock::typing);
    if let Err(error) = target.submit(text) {
        return Ok(Err(error));
    }
    drop(typing);
    Ok(confirm(before))
}

/// Moves a running agent to another model, effort, or both through its
/// provider's own commands, behind the same guards as a prompt: never into an
/// open question or approval. A Mod queues them behind a running turn; a
/// harness without one takes them typed, only while idle. The saved launch a restore repeats
/// takes them once the agent did. The owner's and supervised plugins' alone.
fn set_agent_choice(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    control.require_owner(name)?;
    let args: SetAgentChoice = serde_json::from_value(arguments)?;
    let id = match (args.id, args.conversation_key) {
        (Some(id), None) => id,
        (None, Some(key)) => control
            .live_handle(&key)
            .context(InputBlockReason::NotRunning)?,
        _ => bail!("Give either id or conversation_key"),
    };
    let choice = vendetta_agents::agents::harnesses::Choice {
        model: args.model,
        effort: args.effort,
    };
    let (_, agent) = control.resolve(&id)?;
    let commands = vendetta_agents::agents::harnesses::live_commands(&agent.provider, &choice)?;
    let reject = |reason: InputBlockReason| {
        Ok(serde_json::to_value(ChoiceSet {
            id: id.clone(),
            changed: false,
            refused: Some(Refused {
                rejected: true,
                reason,
                message: reason.message().into(),
            }),
            applied: None,
        })?)
    };
    // A bridge that changes them itself (omp's) does so at once, mid-turn too,
    // never as text a prompt would carry.
    let start = control
        .agents
        .get(&id)
        .context("Agent identity unavailable")?
        .start
        .clone();
    let capabilities = vendetta_agents::agents::harness::capabilities(agent.provider.as_str());
    if !capabilities.has_mod
        && capabilities.native_interaction
        && vendetta_agents::agents::interactive::inspect(&agent, &start)
            .ok()
            .flatten()
            .is_some_and(|inspection| inspection.choice_supported)
    {
        if agent.question_pending || agent.state == State::Approval {
            return reject(InputBlockReason::QuestionPending);
        }
        if let Err(error) = vendetta_agents::agents::interactive::choose(
            &agent,
            &start,
            choice.model.as_deref(),
            choice.effort.as_deref(),
        ) {
            if vendetta_agents::agents::interactive::rejected(&error) {
                return reject(InputBlockReason::Unavailable);
            }
            return Err(error);
        }
        return chosen(control, id, choice, false);
    }
    // Typed commands would reach a working agent's turn: only while idle.
    let queued = agent.state == State::Running;
    if queued && !capabilities.has_mod {
        return reject(InputBlockReason::Working);
    }
    let mut typing_lock = None;
    for command in &commands {
        let target = match control.typing_preflight(
            &id,
            vendetta_agents::agents::harness::capabilities(agent.provider.as_str()).has_mod,
            true,
            &mut typing_lock,
        ) {
            Ok(target) => target,
            Err(reason) => return reject(reason),
        };
        let (pane, current) = control.resolve(&id)?;
        let start = control
            .agents
            .get(&id)
            .context("Agent identity unavailable")?
            .start
            .clone();
        match target {
            // A harness that shows where typed text went confirms the command
            // was taken, and not refused.
            Some(target) => {
                match submit_guarded(
                    &current,
                    pane.as_ref(),
                    &*control.terminals,
                    &*target,
                    command,
                    typing_lock.as_ref(),
                ) {
                    Err(reason) => return reject(reason),
                    Ok(result) => result?,
                }
            }
            None => {
                match vendetta_agents::agents::interactive::send_text(
                    &current, &start, command, false, None,
                ) {
                    Ok(_) => {}
                    Err(error) if vendetta_agents::agents::interactive::rejected(&error) => {
                        let stopped =
                            vendetta_agents::agents::interactive::inspect(&current, &start)
                                .ok()
                                .flatten()
                                .is_some_and(|inspection| inspection.stopped);
                        return reject(if stopped {
                            InputBlockReason::Stopped
                        } else {
                            InputBlockReason::Unavailable
                        });
                    }
                    // Claude asks in its terminal to confirm the change, which
                    // waits for that answer.
                    Err(error)
                        if error.downcast_ref() == Some(&InputBlockReason::TerminalPrompt) =>
                    {
                        return reject(InputBlockReason::TerminalPrompt);
                    }
                    Err(error) => return Err(error),
                }
            }
        }
    }
    chosen(control, id, choice, queued)
}

/// The receipt of a change that reached the agent, its saved launch updated.
fn chosen(
    control: &mut Control,
    id: String,
    choice: vendetta_agents::agents::harnesses::Choice,
    queued: bool,
) -> Result<Value> {
    control.prompted(&id);
    let identity = control
        .agents
        .get(&id)
        .context("Agent identity unavailable")?;
    // The change reached the agent: a launch that cannot be updated keeps
    // the agent's new model all the same, and says so.
    let saved = vendetta_agents::agents::launch::rechoose(
        &identity.server,
        identity.pane_pid,
        &identity.pane_start,
        &identity.provider,
        &identity.session_id,
        &choice,
    );
    Ok(serde_json::to_value(ChoiceSet {
        id,
        changed: true,
        refused: None,
        applied: Some(ChoiceApplied {
            queued,
            model: choice.model,
            effort: choice.effort,
            saved: saved.as_ref().is_ok_and(|saved| *saved),
            save_error: saved.err().map(|error| format!("{error:#}")),
        }),
    })?)
}

fn interrupt_agent(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let args: InterruptAgent = serde_json::from_value(arguments)?;
    let reject = |reason: InputBlockReason| {
        Ok(serde_json::to_value(Interrupted {
            id: args.id.clone(),
            interrupt_sent: false,
            rejected: true,
            reason: Some(reason),
        })?)
    };
    // Checks before sending are read-only; their rejection sends nothing.
    let (pane, agent) = match control.writable(&args.id, true) {
        Ok(target) => target,
        Err(error) => return reject(InputBlockReason::from_error(error)),
    };
    // A harness that reads its screen may show work its status does not.
    if agent.state != State::Running
        && !vendetta_agents::agents::screen_input::runs_on_screen(
            &agent,
            pane.as_ref(),
            &*control.terminals,
        )
    {
        return reject(InputBlockReason::NotRunning);
    }
    if agent.question_pending {
        return reject(InputBlockReason::QuestionPending);
    }
    // A native bridge ends the turn as Escape does, with or without
    // a terminal; others take Ctrl+C in their pinned pane.
    if vendetta_agents::agents::harness::capabilities(agent.provider.as_str()).native_interaction {
        let start = &control
            .agents
            .get(&args.id)
            .context("Agent identity unavailable")?
            .start;
        use vendetta_agents::agents::interactive::{self, SendNow};
        // Send now names its prompt to a Mod, which tells one still held
        // from one the turn took.
        let mut command = None;
        if let Some(prompt) = &args.held {
            match control
                .prompts
                .as_ref()
                .map(|prompts| prompts.lock().unwrap().withdrawable(prompt))
            {
                Some(Err(vendetta_agents::agents::prompts::NotWithdrawn::Read)) => {
                    return reject(InputBlockReason::Taken);
                }
                Some(Ok((target, held)))
                    if target.pid == agent.pid
                        && vendetta_agents::agents::harness::capabilities(
                            agent.provider.as_str(),
                        )
                        .has_mod =>
                {
                    command = Some(held);
                }
                _ => {}
            }
        }
        let send_now = match (&args.held, &command) {
            (None, _) => SendNow::No,
            (Some(_), None) => SendNow::Held,
            (Some(_), Some(command)) => SendNow::Prompt(command),
        };
        match interactive::interrupt(&agent, start, send_now) {
            Ok(()) => {}
            Err(error) if error.is::<interactive::Taken>() => {
                return reject(InputBlockReason::Taken);
            }
            Err(error) if error.is::<interactive::AfterTurn>() => {
                return reject(InputBlockReason::AfterTurn);
            }
            Err(error) if interactive::rejected(&error) => {
                return reject(InputBlockReason::Unavailable);
            }
            Err(error) => {
                eprintln!(
                    "vendetta: native interrupt of {} failed: {error:#}",
                    args.id
                );
                return Err(error);
            }
        }
    } else {
        let Some(pane) = pane else {
            return reject(InputBlockReason::NoTerminal);
        };
        use vendetta_agents::agents::screen_input::{self, Stop};
        // A harness that reads its screen types its own stop, key by key
        // (agy: Esc, then its background tasks killed); others take Ctrl+C.
        match screen_input::interrupt(
            &agent,
            &pane,
            control.terminals.clone(),
            control.terminals.pin(&pane)?,
        )? {
            Stop::Sent => {}
            Stop::Busy => return reject(InputBlockReason::Busy),
            // Nothing typed: the caller settles at once, nothing uncertain.
            Stop::Refused(why) => {
                eprintln!("vendetta: interrupt of {} refused: {why}", args.id);
                return reject(InputBlockReason::Unavailable);
            }
            Stop::Leaves => {
                let Ok(_lock) = screen_input::stop_lock_pane(&pane) else {
                    return reject(InputBlockReason::Busy);
                };
                control
                    .terminals
                    .pin(&pane)?
                    .key(vendetta_agents::terminals::terminal::KeyPress::ctrl('c'))?;
            }
        }
    }
    Ok(serde_json::to_value(Interrupted {
        id: args.id,
        interrupt_sent: true,
        ..Interrupted::default()
    })?)
}

/// Who sent a prompt the scheduler submitted from its own process.
fn record_prompt(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    let args: RecordPrompt = serde_json::from_value(arguments)?;
    claimed_origin(&args.origin)?;
    ensure!(
        args.text_hash.len() == 64
            && args
                .text_hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && !args.conversation_key.is_empty()
            && args.conversation_key.len() <= 512,
        "Invalid prompt record"
    );
    ensure!(
        control.launcher().is_none(),
        "An agent's prompts are its own"
    );
    if !control.scheduler_caller() {
        control.require_owner_or_worker(name)?;
    }
    let prompts = control
        .prompts
        .as_ref()
        .context("Prompts are not tracked here")?;
    let id = prompts.lock().unwrap().record(
        args.conversation_key,
        args.text_hash,
        args.origin,
        chrono::Utc::now().timestamp_millis(),
    );
    Ok(serde_json::to_value(Recorded { prompt: id })?)
}

/// Withdraws a waiting prompt where its harness still holds it: the owner's
/// alone. `{prompt, cancelled: true}` once withdrawn, else `cancelled: false`
/// with a `reason`; an outcome the bridge leaves unknown is an error, never
/// tried again.
fn cancel_prompt(control: &mut Control, name: &str, arguments: Value) -> Result<Value> {
    let args: CancelPrompt = serde_json::from_value(arguments)?;
    control.require_owner_or_worker(name)?;
    let prompts = control
        .prompts
        .clone()
        .context("Prompts are not tracked here")?;
    let refused = |reason: &str| {
        Ok(serde_json::to_value(Cancelled {
            prompt: args.prompt.clone(),
            cancelled: false,
            reason: Some(reason.to_owned()),
        })?)
    };
    let withdrawable = prompts.lock().unwrap().withdrawable(&args.prompt);
    let (target, command) = match withdrawable {
        Ok(held) => held,
        Err(why) => return refused(why.reason()),
    };
    // Only the exact process it went to can still hold it.
    if vendetta_agents::agents::discovery::process_start(target.pid) != target.start {
        return refused("gone");
    }
    match vendetta_agents::agents::prompts::withdraw(&target, &command) {
        Ok(()) => {
            prompts
                .lock()
                .unwrap()
                .cancel(&args.prompt, chrono::Utc::now().timestamp_millis());
            Ok(serde_json::to_value(Cancelled {
                prompt: args.prompt.clone(),
                cancelled: true,
                reason: None,
            })?)
        }
        // No longer held: it went to the agent, or is going.
        Err(error) if vendetta_agents::agents::interactive::rejected(&error) => {
            refused("delivered")
        }
        Err(error) => {
            eprintln!(
                "vendetta: withdrawing prompt {} is uncertain: {error:#}",
                args.prompt
            );
            Err(error.context("Whether the prompt was withdrawn is unknown; it is not tried again"))
        }
    }
}

/// Where a listed agent works: its work tree's top and branch, read with
/// `rev-parse` in its working directory, which runs nothing of the repo's.
/// For a sandbox's agent the host asks the sandbox, which reads its own.
fn agent_place(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    control.require_supervised("agent_place")?;
    let AgentPlace { id } = serde_json::from_value(arguments)?;
    let pid = control
        .agents
        .get(&id)
        .map(|identity| identity.pid)
        .context("Unknown agent handle; call list_agents first")?;
    let cwd = vendetta_protocol::process::cwd(pid).context("Its working directory is gone")?;
    let place = vendetta_people::people::sandboxes::inside::with_place(
        json!({"cwd": cwd.to_string_lossy()}),
    );
    let text = |key: &str| place[key].as_str().map(str::to_owned);
    Ok(serde_json::to_value(WorkTree {
        top: text("top"),
        branch: text("branch"),
    })?)
}

/// Who is calling, as a plugin command's plugin is told: the nearest agent
/// among the caller's ancestors, its working directory, and whether it is
/// the owner (a supervised plugin, the chooser, or no agent's process).
fn caller_identity(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let _: CallerIdentity = serde_json::from_value(arguments)?;
    let owner = control.is_owner();
    let agent = if owner { None } else { control.launcher() };
    let cwd = control
        .peer
        .and_then(vendetta_protocol::process::cwd)
        .map(|path| path.display().to_string());
    Ok(serde_json::to_value(Caller {
        owner: owner || agent.is_none(),
        conversation_key: agent,
        cwd,
    })?)
}

/// A manager settles reminders of members it needs nothing more from; the
/// owner settles every manager's.
fn acknowledge_members(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    use vendetta_protocol::rpc::teams::{AcknowledgeMembers, Acknowledged};
    let request: AcknowledgeMembers = serde_json::from_value(arguments)?;
    ensure!(!request.agents.is_empty(), "Name a member to acknowledge");
    // A key as a reminder named it, and as this worker holds it: one of its own
    // agents wrapped in its own worker id is that agent.
    let own = vendetta_base::enrollment::worker_id();
    let mut keys = request.agents.clone();
    keys.extend(request.agents.iter().filter_map(|key| {
        let down = vendetta_agents::agents::shared::down(own.as_deref()?, key);
        (down != *key).then_some(down)
    }));
    if control.is_owner() {
        vendetta_agents::agents::relay::acted(None, &keys);
        return Ok(serde_json::to_value(Acknowledged {
            agents: request.agents,
            ..Acknowledged::default()
        })?);
    }
    let caller = control
        .launcher()
        .context("Only a manager or the owner acknowledges members")?;
    let teams = vendetta_agents::agents::teams::current();
    // A member, or any key a reminder to this manager names, as one left behind
    // by a member since released.
    let settles = |agent: &String| {
        let down = own.as_deref().map_or_else(
            || agent.clone(),
            |id| vendetta_agents::agents::shared::down(id, agent),
        );
        teams.manages(&caller, &down) || vendetta_agents::agents::relay::names(&caller, agent)
    };
    if let Some(other) = request.agents.iter().find(|agent| !settles(agent)) {
        return Ok(serde_json::to_value(Acknowledged {
            agents: Vec::new(),
            rejected: true,
            reason: Some(format!("{other} is not a member of your team")),
        })?);
    }
    vendetta_agents::agents::relay::acted(Some(&caller), &keys);
    Ok(serde_json::to_value(Acknowledged {
        agents: request.agents,
        ..Acknowledged::default()
    })?)
}

/// A manager's quiet turn, the calling agent's, needs the owner after all.
fn notify_reply(control: &mut Control, _name: &str, arguments: Value) -> Result<Value> {
    let _: NotifyReply = serde_json::from_value(arguments)?;
    let caller = control
        .launcher()
        .context("Only an agent flags its own reply; the caller is not one")?;
    let flagged = if vendetta_agents::agents::relay::flag(&caller) {
        Flagged {
            conversation_key: caller,
            flagged: true,
            ..Flagged::default()
        }
    } else {
        Flagged {
            conversation_key: caller,
            flagged: false,
            rejected: true,
            reason: Some(
                "No quiet turn of yours is running: replies to the owner's prompts reach them anyway"
                    .into(),
            ),
        }
    };
    Ok(serde_json::to_value(flagged)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_links_cache_serves_repeated_lookups_for_same_reply() {
        let key = ReplyLinksKey {
            provider: "fixture".into(),
            session_id: "s-cache".into(),
            conversation: "c-cache".into(),
            cwd: "/wt".into(),
            anchor: "anchor-cache".into(),
        };
        let target = std::path::PathBuf::from("/wt/docs/a.md");
        {
            let mut cache = REPLY_LINKS_CACHE.lock().unwrap();
            cache.insert(
                key.clone(),
                CachedReplyLinks {
                    cached_at: std::time::Instant::now(),
                    links: vec![(target.clone(), vendetta_media::video::Linked::File)],
                },
            );
        }
        let found = {
            let cache = REPLY_LINKS_CACHE.lock().unwrap();
            cache.get(&key).and_then(|entry| {
                entry
                    .links
                    .iter()
                    .find(|(path, _)| path == &target)
                    .map(|(_, kind)| *kind)
            })
        };
        assert_eq!(found, Some(vendetta_media::video::Linked::File));
        assert_eq!(
            extract_reply_links("Read [a](file:///wt/docs/../docs/a.md).", "/wt"),
            vec![(target, vendetta_media::video::Linked::File)]
        );
    }

    #[test]
    fn reply_links_cache_is_isolated_per_instance() {
        let first = vendetta_instance::Instance::new("first");
        let second = vendetta_instance::Instance::new("second");
        let key = ReplyLinksKey {
            provider: "fixture".into(),
            session_id: "s-isolated".into(),
            conversation: "c-isolated".into(),
            cwd: "/wt".into(),
            anchor: "anchor-isolated".into(),
        };
        let target = std::path::PathBuf::from("/wt/docs/a.md");
        first.run(|| {
            REPLY_LINKS_CACHE.lock().unwrap().insert(
                key.clone(),
                CachedReplyLinks {
                    cached_at: std::time::Instant::now(),
                    links: vec![(target.clone(), vendetta_media::video::Linked::File)],
                },
            );
        });
        assert!(first.run(|| REPLY_LINKS_CACHE.lock().unwrap().contains_key(&key)));
        assert!(!second.run(|| REPLY_LINKS_CACHE.lock().unwrap().contains_key(&key)));
    }
}
