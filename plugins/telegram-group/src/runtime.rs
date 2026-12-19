//! Runtime event loop for `vendetta-telegram-group`.
//!
//! Uses two control-socket connections (`feed` for subscriptions and reads,
//! `actions` for `resume_agent` and `plugin_prompt`), a background Telegram
//! `getUpdates` poller thread, a 120s `Heartbeat`, and `watch_termination`.

use crate::{
    PLUGIN,
    config::{GroupBinding, Settings, validate},
    resolve::{BindingStatus, ResolvedBindings, TargetAgent, resolve_all_bindings},
    state::{Listed, ListedBefore, PersistedTurn, PromptBefore, StateStore},
    telegram_io::{
        AlbumMember, BotMessageTracker, InboundAction, InboundMedia, decode_update,
        format_group_prompt, get_updates_long_poll, send_audio, send_chunk, send_document,
        send_media_group, send_photo, send_video,
    },
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use vendetta_chat_router::{
    MAX_DOCUMENT_BYTES, ResumedReadiness, photo_cache::Cache as PhotoCache, resumed_agent_readiness,
};
use vendetta_media::{Image, MAX_IMAGE_BYTES};
use vendetta_protocol::{
    AgentInfo, CallerKind, Client, Event, Heartbeat, MethodDeclaration, ServiceCall,
    ServiceDeclaration, State, Topic, now_ms,
    rpc::{
        Request as RpcRequest,
        agents::{HistoryListing, ListAgents, ListHistory},
        conversation::{
            AgentMessage, HistoryMessage, ReadAgentHistory, ReadAgentMessages, ReadFinal,
        },
        launch::ResumeAgent,
        plugins::{Delivery as PromptDelivery, ListPrompts, PluginPrompt, PromptState},
    },
    terminating, uncertain,
};
use vendetta_telegram_bot::{
    api::{self, BotClient, BotIdentity, MAX_REPLY_FILE_BYTES, MAX_VOICE_DOWNLOAD},
    render::{Chunk, MAX_UNITS, render_markdown_default, render_plain},
};
use vendetta_ui_common::plugin::{config_flag, plugin_table};

const HEARTBEAT_LIMIT: Duration = Duration::from_secs(120);
const POLL_TIMEOUT_SECS: u64 = 25;
const POLL_ERROR_BACKOFF: Duration = Duration::from_secs(2);
const EVENT_WAIT: Duration = Duration::from_millis(150);
const TYPING_INTERVAL: Duration = Duration::from_secs(4);
const TURN_REPLY_TTL: Duration = Duration::from_secs(600);
const READ_RETRY: Duration = Duration::from_secs(2);
const FINISHING_TURN_GRACE: Duration = Duration::from_secs(8);
const RESUME_WAIT: Duration = Duration::from_secs(30);
const RESUME_POLL: Duration = Duration::from_millis(150);
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const HISTORY_LIMIT: usize = 200;
const MAX_TRANSCRIPT_PAGES: usize = 64;
const ALBUM_QUIET: Duration = Duration::from_secs(2);
const ALBUM_DEADLINE: Duration = Duration::from_secs(10);
const MAX_PENDING_ALBUMS: usize = 128;
const MAX_COMBINED_IMAGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_COMBINED_DOCUMENT_BYTES: usize = 40 * 1024 * 1024;

/// Control-socket client abstraction so `run_loop` can run against
/// either the real `vendetta_protocol::Client` or an in-memory worker fake.
pub(crate) trait WorkerClient: Send + 'static {
    fn subscribe(&self, topics: &[Topic]) -> Result<()>;
    fn call(&self, method: &str, params: Value) -> Result<Value>;
    fn call_timeout(&self, method: &str, params: Value, timeout: Duration) -> Result<Value>;
    fn next_event(&self, timeout: Duration) -> Result<Option<Event>>;
    fn drain_events(&self) -> Result<Vec<Event>>;
    fn closed(&self) -> bool;
}

impl WorkerClient for Client {
    fn subscribe(&self, topics: &[Topic]) -> Result<()> {
        Client::subscribe(self, topics)
    }

    fn call(&self, method: &str, params: Value) -> Result<Value> {
        Client::call(self, method, params)
    }

    fn call_timeout(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        Client::call_timeout(self, method, params, timeout)
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        Client::next_event(self, timeout)
    }

    fn drain_events(&self) -> Result<Vec<Event>> {
        Client::drain_events(self)
    }

    fn closed(&self) -> bool {
        Client::closed(self)
    }
}

fn worker_request<R: RpcRequest>(
    client: &dyn WorkerClient,
    request: &R,
    timeout: Duration,
) -> Result<R::Reply> {
    let params = request.params()?;
    let reply = client.call_timeout(R::METHOD, params, timeout)?;
    Ok(serde_json::from_value(reply)?)
}

/// Runtime tuning parameters (overridable in loopback tests).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PollConfig {
    pub poll_timeout_secs: u64,
    pub poll_error_backoff: Duration,
    pub event_wait: Duration,
    pub typing_interval: Duration,
    pub finishing_turn_grace: Duration,
    /// How soon replies a read could not yet tell the group's are read again.
    pub read_retry: Duration,
    pub album_quiet: Duration,
    pub album_deadline: Duration,
    pub resume_wait: Duration,
    pub resume_poll: Duration,
    pub retry_min: Duration,
    pub retry_max: Duration,
}

impl Default for PollConfig {
    fn default() -> Self {
        Self {
            poll_timeout_secs: POLL_TIMEOUT_SECS,
            poll_error_backoff: POLL_ERROR_BACKOFF,
            event_wait: EVENT_WAIT,
            typing_interval: TYPING_INTERVAL,
            finishing_turn_grace: FINISHING_TURN_GRACE,
            read_retry: READ_RETRY,
            album_quiet: ALBUM_QUIET,
            album_deadline: ALBUM_DEADLINE,
            resume_wait: RESUME_WAIT,
            resume_poll: RESUME_POLL,
            retry_min: Duration::from_secs(1),
            retry_max: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Debug)]
struct GroupTurn {
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    idle_since: Option<Instant>,
    last_typing_at: Option<Instant>,
    submitted: bool,
    seen_busy: bool,
    replied: bool,
    started_ms: u64,
    /// `prompt_hash`es the group's prompt can show as in a transcript, once submitted.
    prompt_hashes: Vec<String>,
    /// The newest prompt the transcript showed just before the group's: none known, read by time.
    prompt_before: Option<PromptBefore>,
    /// The group's prompt's id in the worker's `prompts` listing, and the newest id listed
    /// just before it was sent.
    listed: Listed,
    /// When a read found replies it could not yet tell the group's: it is read again later.
    read_deferred_at: Option<Instant>,
}

struct PendingSend {
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    payload: OutboundPayload,
    next_attempt_at: Instant,
}

enum OutboundPayload {
    Chunk(Chunk),
    Photo(Image),
    MediaGroup(Vec<Image>),
    Video {
        bytes: Vec<u8>,
        name: String,
        mime: String,
        caption: Option<String>,
    },
    Audio {
        bytes: Vec<u8>,
        name: String,
        mime: String,
        caption: Option<String>,
    },
    Document {
        bytes: Vec<u8>,
        name: String,
        mime: String,
        caption: Option<String>,
        disable_content_type_detection: bool,
    },
}

type AlbumKey = (i64, Option<i64>, i64, String);

struct PendingAlbum {
    first: Instant,
    last: Instant,
    first_message_id: i64,
    addressed_message_id: Option<i64>,
    members: Vec<AlbumMember>,
}

enum ActionJob {
    DeliverPrompt {
        chat_id: i64,
        thread_id: Option<i64>,
        message_id: i64,
        binding: GroupBinding,
        prompt_text: String,
        media: InboundMedia,
        target_key: String,
        needs_resume: bool,
        already_baselined: bool,
    },
}

enum ActionOutcome {
    Submitted {
        chat_id: i64,
        thread_id: Option<i64>,
        message_id: i64,
        conversation_key: String,
        agent_id: String,
        baseline_cursor: Option<String>,
        prompt_hashes: Vec<String>,
        prompt_before: Option<PromptBefore>,
        listed: Listed,
    },
    Rejected {
        chat_id: i64,
        message_id: i64,
        conversation_key: String,
        reason: String,
    },
    Failed {
        chat_id: i64,
        message_id: i64,
        conversation_key: String,
        error: String,
    },
    Uncertain {
        chat_id: i64,
        message_id: i64,
        conversation_key: String,
    },
}

/// Entry point invoked by `vendetta-telegram-group`.
pub fn run() -> Result<()> {
    let explicit = config_flag(
        "vendetta-telegram-group",
        env!("CARGO_PKG_VERSION"),
        "Telegram group bridge plugin; started by the notification worker",
    );
    vendetta_protocol::supervise()?;
    let table = plugin_table::<Settings>(explicit.as_deref(), PLUGIN)?;
    let settings = table
        .settings
        .context("plugins.telegram-group is not configured")?;
    validate(&settings)?;

    let state = StateStore::open_default()?;
    let stop = Arc::new(AtomicBool::new(false));
    let token = settings.token.load(&stop)?;
    let bot = BotClient::new(token, stop.clone())?;
    let identity = bot.get_me()?;

    let feed = Client::from_env(PLUGIN)?;
    let actions = Client::from_env(PLUGIN)?;
    run_loop(
        settings,
        state,
        bot,
        identity,
        feed,
        actions,
        stop,
        PollConfig::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_loop<F: WorkerClient, A: WorkerClient>(
    settings: Settings,
    mut state: StateStore,
    bot: BotClient,
    identity: BotIdentity,
    feed: F,
    actions: A,
    stop: Arc<AtomicBool>,
    config: PollConfig,
) -> Result<()> {
    feed.subscribe(&[
        Topic::Agents,
        Topic::Transcripts,
        Topic::History,
        Topic::ServiceCalls,
        Topic::Resync,
    ])?;
    feed.call("set_services", json!({ "services": service_declaration() }))?;
    feed.call("report_health", json!({"state": "running"}))?;

    let heartbeat = Heartbeat::new("telegram-group", HEARTBEAT_LIMIT);
    let mut tracker = BotMessageTracker::default();

    let mut agents = fetch_agents(&feed)?;
    let mut history = fetch_history(&feed, &settings, &heartbeat)?;
    let (mut active_turns, mut cursors) =
        restore_persisted_turns(&state, config.finishing_turn_grace);
    let mut in_flight_keys: HashSet<String> = HashSet::new();
    let mut outbound_queue: VecDeque<PendingSend> = VecDeque::new();
    let mut pending_albums: HashMap<AlbumKey, PendingAlbum> = HashMap::new();
    let mut waiting = Waiting::default();

    let mut resolved = resolve_current(&settings, &agents, &history);

    // Baseline existing bound conversations at startup so historical messages are never replayed,
    // while keeping persisted pre-turn cursors for turns that were active across a restart.
    sync_baselines(
        &feed,
        &agents,
        &resolved,
        &in_flight_keys,
        &mut cursors,
        &heartbeat,
    );
    if !active_turns.is_empty() {
        deliver_new_replies(
            &feed,
            &mut outbound_queue,
            &agents,
            &resolved,
            true,
            &HashSet::new(),
            &mut cursors,
            &mut active_turns,
            &heartbeat,
            config.read_retry,
        );
        drain_outbound_queue_with_retry_bounds(
            &bot,
            &mut tracker,
            &mut outbound_queue,
            &heartbeat,
            config.retry_min,
            config.retry_max,
        );
    }
    sync_persisted_turns(&mut state, &active_turns, &cursors, &outbound_queue)?;

    let (poll_tx, poll_rx) = mpsc::channel::<Vec<Value>>();
    let poll_bot = bot.clone_client()?;
    let initial_offset = state.data.last_update_id.map(|id| id.saturating_add(1));
    let poll_stop = stop.clone();
    let poll_timeout = config.poll_timeout_secs;
    let poll_backoff = config.poll_error_backoff;
    let poll_handle = thread::Builder::new()
        .name("telegram-group-poll".into())
        .spawn(move || {
            poll_updates_loop(
                poll_bot,
                initial_offset,
                poll_timeout,
                poll_backoff,
                poll_tx,
                poll_stop,
            );
        })
        .context("Start Telegram poll thread")?;

    let (action_tx, action_rx) = mpsc::channel::<ActionJob>();
    let (outcome_tx, outcome_rx) = mpsc::channel::<ActionOutcome>();
    let action_stop = stop.clone();
    let action_bot = bot.clone_client()?;
    let media_cache = PhotoCache::new(state.media_dir())?;
    let action_typing_interval = config.typing_interval;
    let action_resume_wait = config.resume_wait;
    let action_resume_poll = config.resume_poll;
    let action_handle = thread::Builder::new()
        .name("telegram-group-actions".into())
        .spawn(move || {
            actions_worker(
                actions,
                action_bot,
                media_cache,
                action_rx,
                outcome_tx,
                action_typing_interval,
                action_resume_wait,
                action_resume_poll,
                action_stop,
            );
        })
        .context("Start Telegram group actions thread")?;

    let result = (|| -> Result<()> {
        while !terminating() && !stop.load(Ordering::Relaxed) {
            heartbeat.beat();
            ensure!(!feed.closed(), "Control connection closed");

            // 1. Process inbound Telegram updates from the poller thread.
            while let Ok(updates) = poll_rx.try_recv() {
                for update in updates {
                    heartbeat.beat();
                    let decoded = decode_update(
                        &update,
                        &identity,
                        |chat_id| find_binding(&settings, chat_id),
                        &settings.allowed_user_ids,
                        &tracker,
                    );
                    let decoded = match decoded {
                        Ok(decoded) => decoded,
                        Err(err) => {
                            eprintln!("vendetta-telegram-group: ignore malformed update: {err:#}");
                            continue;
                        }
                    };
                    state.set_last_update_id(decoded.update_id)?;
                    let Some(inbound) = decoded.inbound else {
                        continue;
                    };
                    let Some((binding, status)) =
                        find_binding_with_status(&settings, &resolved, inbound.chat_id)
                    else {
                        continue;
                    };
                    match inbound.action {
                        InboundAction::Help => {
                            let uname = identity.username.as_deref().unwrap_or("bot");
                            let text = format!(
                                "Mention @{uname} or reply to one of my messages to prompt the bound agent.\nCommands: /status, /help"
                            );
                            enqueue_plain(
                                &mut outbound_queue,
                                inbound.chat_id,
                                inbound.thread_id,
                                Some(inbound.message_id),
                                &text,
                            );
                        }
                        InboundAction::Status => {
                            let msg = format_status_message(status, inbound.chat_id);
                            enqueue_plain(
                                &mut outbound_queue,
                                inbound.chat_id,
                                inbound.thread_id,
                                Some(inbound.message_id),
                                &msg,
                            );
                        }
                        InboundAction::Prompt { text, media } => {
                            submit_group_prompt(
                                &feed,
                                &bot,
                                binding,
                                status,
                                &resolved,
                                &cursors,
                                &mut in_flight_keys,
                                &mut active_turns,
                                &mut waiting,
                                &action_tx,
                                GroupPrompt {
                                    chat_id: inbound.chat_id,
                                    thread_id: inbound.thread_id,
                                    message_id: inbound.message_id,
                                    text,
                                    media,
                                    refusals: 0,
                                },
                            );
                        }
                        InboundAction::AlbumMember(member) => {
                            let key = (
                                inbound.chat_id,
                                inbound.thread_id,
                                inbound.user_id,
                                member.media_group_id.clone(),
                            );
                            let now = Instant::now();
                            if !pending_albums.contains_key(&key)
                                && pending_albums.len() >= MAX_PENDING_ALBUMS
                                && let Some(oldest) = pending_albums
                                    .iter()
                                    .min_by_key(|(_, a)| a.first)
                                    .map(|(k, _)| k.clone())
                            {
                                pending_albums.remove(&oldest);
                            }
                            let entry = pending_albums.entry(key).or_insert_with(|| PendingAlbum {
                                first: now,
                                last: now,
                                first_message_id: inbound.message_id,
                                addressed_message_id: None,
                                members: Vec::new(),
                            });
                            entry.last = now;
                            if member.addressed && entry.addressed_message_id.is_none() {
                                entry.addressed_message_id = Some(inbound.message_id);
                            }
                            entry.members.push(*member);
                        }
                    }
                }
            }

            // 1b. Flush completed albums whose quiet window or max deadline has elapsed.
            flush_pending_albums(
                &feed,
                &bot,
                &settings,
                &resolved,
                &cursors,
                &mut pending_albums,
                &mut in_flight_keys,
                &mut active_turns,
                &mut waiting,
                &mut outbound_queue,
                &action_tx,
                config.album_quiet,
                config.album_deadline,
                Instant::now(),
            );

            // 2. Process completed prompt/resume actions.
            while let Ok(outcome) = outcome_rx.try_recv() {
                match outcome {
                    ActionOutcome::Submitted {
                        chat_id,
                        thread_id,
                        message_id,
                        conversation_key,
                        agent_id,
                        baseline_cursor,
                        prompt_hashes,
                        prompt_before,
                        listed,
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        waiting.sent.remove(&conversation_key);
                        if let Some(cursor) = baseline_cursor {
                            cursors.entry(conversation_key.clone()).or_insert(cursor);
                        }
                        let _ = bot.set_message_reaction(chat_id, message_id, "👍", false);
                        let _ = bot.send_chat_action(chat_id, thread_id, "typing");
                        // Refresh agents so `is_busy` / `seen_busy` reflects the post-submit state
                        // (and newly resumed agents appear immediately for `deliver_for_conversation`).
                        if let Ok(fresh_agents) = fetch_agents(&feed) {
                            agents = fresh_agents;
                            resolved = resolve_current(&settings, &agents, &history);
                            end_turns_busy_again(&resolved, &mut active_turns);
                        }
                        let live_agent = agents
                            .iter()
                            .find(|a| a.conversation_key == conversation_key);
                        let read_agent_id = live_agent.map_or(agent_id.clone(), |a| a.id.clone());
                        let agent_cwd =
                            live_agent.map_or_else(std::path::PathBuf::new, |a| a.cwd.clone());
                        let is_sandboxed = live_agent.is_some_and(|a| a.sandbox.is_some());
                        let is_busy = live_agent.is_some_and(agent_is_busy_or_waiting);
                        let is_conflicted = resolved.conflicted_keys.contains(&conversation_key)
                            || resolved.conflicted_chats.contains(&chat_id);
                        if let Some(turn) = active_turns.get_mut(&conversation_key) {
                            turn.last_typing_at = Some(Instant::now());
                            turn.idle_since = None;
                            turn.submitted = true;
                            turn.prompt_hashes = prompt_hashes;
                            turn.prompt_before = prompt_before;
                            turn.listed = listed;
                            if is_busy {
                                turn.seen_busy = true;
                            }
                            // Keep the turn through this read: the agent list predates it, so
                            // an idle agent here may already be running and still replying.
                            deliver_for_conversation(
                                &feed,
                                &mut outbound_queue,
                                &conversation_key,
                                &read_agent_id,
                                &agent_cwd,
                                is_sandboxed,
                                true,
                                is_conflicted,
                                &mut cursors,
                                &mut active_turns,
                                &heartbeat,
                            );
                            if !is_busy
                                && active_turns
                                    .get(&conversation_key)
                                    .is_some_and(|turn| turn.replied)
                            {
                                // A reply came in after that list: list again to tell a turn that
                                // has finished from one still writing its later replies.
                                if let Ok(fresh_agents) = fetch_agents(&feed) {
                                    agents = fresh_agents;
                                    resolved = resolve_current(&settings, &agents, &history);
                                }
                                let busy_now = agents
                                    .iter()
                                    .find(|a| a.conversation_key == conversation_key)
                                    .is_some_and(agent_is_busy_or_waiting);
                                if busy_now {
                                    if let Some(turn) = active_turns.get_mut(&conversation_key) {
                                        turn.seen_busy = true;
                                    }
                                } else {
                                    // Done: read once more for what it wrote between the two.
                                    deliver_for_conversation(
                                        &feed,
                                        &mut outbound_queue,
                                        &conversation_key,
                                        &read_agent_id,
                                        &agent_cwd,
                                        is_sandboxed,
                                        false,
                                        is_conflicted,
                                        &mut cursors,
                                        &mut active_turns,
                                        &heartbeat,
                                    );
                                    if active_turns
                                        .get(&conversation_key)
                                        .is_some_and(|turn| turn.read_deferred_at.is_none())
                                    {
                                        active_turns.remove(&conversation_key);
                                    }
                                }
                            }
                        }
                    }
                    ActionOutcome::Rejected {
                        chat_id,
                        message_id,
                        conversation_key,
                        reason,
                        ..
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        active_turns.remove(&conversation_key);
                        match waiting.sent.remove(&conversation_key) {
                            // Listed ready but refused: it turned busy first; wait for it again.
                            Some(mut prompt) if prompt.refusals < MAX_REFUSALS => {
                                eprintln!(
                                    "vendetta-telegram-group: prompt for chat {chat_id} ({conversation_key}) refused ({reason}); waiting for the agent"
                                );
                                prompt.refusals += 1;
                                let _ = bot.set_message_reaction(chat_id, message_id, "👀", false);
                                waiting.held.insert(chat_id);
                                waiting
                                    .queues
                                    .entry(chat_id)
                                    .or_default()
                                    .push_front(prompt);
                            }
                            _ => {
                                let _ = bot.set_message_reaction(chat_id, message_id, "👎", false);
                                tell_owner(
                                    &feed,
                                    Some(&conversation_key),
                                    &format!(
                                        "Telegram group {chat_id}: the agent refused a member's message ({reason})."
                                    ),
                                );
                            }
                        }
                    }
                    ActionOutcome::Failed {
                        chat_id,
                        message_id,
                        conversation_key,
                        error,
                        ..
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        active_turns.remove(&conversation_key);
                        waiting.sent.remove(&conversation_key);
                        let _ = bot.set_message_reaction(chat_id, message_id, "👎", false);
                        tell_owner(
                            &feed,
                            Some(&conversation_key),
                            &format!(
                                "Telegram group {chat_id}: a member's message did not reach the agent: {error}"
                            ),
                        );
                    }
                    ActionOutcome::Uncertain {
                        chat_id,
                        message_id,
                        conversation_key,
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        active_turns.remove(&conversation_key);
                        waiting.sent.remove(&conversation_key);
                        let _ = bot.set_message_reaction(chat_id, message_id, "🤷", false);
                        tell_owner(
                            &feed,
                            Some(&conversation_key),
                            &format!(
                                "Telegram group {chat_id}: a member's message may not have reached the agent; it was not sent again."
                            ),
                        );
                    }
                }
            }

            // Flush any immediate responses before waiting on control-socket events.
            drain_outbound_queue_with_retry_bounds(
                &bot,
                &mut tracker,
                &mut outbound_queue,
                &heartbeat,
                config.retry_min,
                config.retry_max,
            );
            sync_persisted_turns(&mut state, &active_turns, &cursors, &outbound_queue)?;

            // 3. Wait for and drain control-socket events.
            let mut events = Vec::new();
            if let Some(first) = feed.next_event(config.event_wait)? {
                events.push(first);
                events.extend(feed.drain_events()?);
            }

            let mut refresh_agents = false;
            let mut refresh_history = false;
            let mut resync = false;
            let mut transcript_processes: HashSet<String> = HashSet::new();
            let mut service_calls: Vec<u64> = Vec::new();

            for event in events {
                match event {
                    Event::Agents => refresh_agents = true,
                    Event::History => refresh_history = true,
                    Event::Transcript { process_key } => {
                        transcript_processes.insert(process_key);
                    }
                    Event::ServiceCall { call, service } if service == PLUGIN => {
                        service_calls.push(call);
                    }
                    Event::ServiceCancelled { .. } => {}
                    Event::Resync => {
                        resync = true;
                        refresh_agents = true;
                        refresh_history = true;
                    }
                    _ => {}
                }
            }

            if refresh_agents {
                agents = fetch_agents(&feed)?;
                waiting.held.clear();
            }
            if refresh_history {
                history = fetch_history(&feed, &settings, &heartbeat)?;
            }

            if refresh_agents || refresh_history {
                resolved = resolve_current(&settings, &agents, &history);
            }
            if refresh_agents {
                end_turns_busy_again(&resolved, &mut active_turns);
            }

            for call in service_calls {
                heartbeat.beat();
                handle_service_call(
                    &feed,
                    &bot,
                    &mut tracker,
                    &settings,
                    &resolved,
                    call,
                    &heartbeat,
                );
            }

            // Baseline any newly bound or newly started live conversations (excluding in-flight resumes).
            sync_baselines(
                &feed,
                &agents,
                &resolved,
                &in_flight_keys,
                &mut cursors,
                &heartbeat,
            );

            // Read and deliver completed replies for bound agents whose transcript grew (or on resync).
            if resync || !transcript_processes.is_empty() {
                deliver_new_replies(
                    &feed,
                    &mut outbound_queue,
                    &agents,
                    &resolved,
                    resync,
                    &transcript_processes,
                    &mut cursors,
                    &mut active_turns,
                    &heartbeat,
                    config.read_retry,
                );
            }

            // If a submitted turn that was seen busy has returned to idle without replying yet,
            // read its transcript once before retiring so replies written at turn end aren't missed.
            flush_finishing_turns(
                &feed,
                &mut outbound_queue,
                &resolved,
                &mut cursors,
                &mut active_turns,
                &heartbeat,
                config.read_retry,
            );

            // Keep typing indicator alive while a group-triggered turn is running,
            // and retire completed turns (`replied`, `seen_busy -> idle` after grace, else TTL).
            refresh_typing(
                &bot,
                &resolved,
                &mut active_turns,
                config.typing_interval,
                config.finishing_turn_grace,
            );

            // Hand each group's oldest waiting message to its agent once the agent is free.
            release_waiting(
                &feed,
                &bot,
                &settings,
                &resolved,
                &mut cursors,
                &mut in_flight_keys,
                &mut active_turns,
                &mut waiting,
                &action_tx,
            );

            // Drain outbound queue each loop tick (handling 429 retry_after backoff).
            drain_outbound_queue_with_retry_bounds(
                &bot,
                &mut tracker,
                &mut outbound_queue,
                &heartbeat,
                config.retry_min,
                config.retry_max,
            );
            sync_persisted_turns(&mut state, &active_turns, &cursors, &outbound_queue)?;
        }
        Ok(())
    })();

    stop.store(true, Ordering::Release);
    drop(action_tx);
    let _ = action_handle.join();
    let _ = poll_handle.join();
    while let Ok(outcome) = outcome_rx.try_recv() {
        if let ActionOutcome::Submitted {
            conversation_key,
            baseline_cursor,
            prompt_hashes,
            prompt_before,
            listed,
            ..
        } = outcome
        {
            if let Some(cursor) = baseline_cursor {
                cursors.entry(conversation_key.clone()).or_insert(cursor);
            }
            if let Some(turn) = active_turns.get_mut(&conversation_key) {
                turn.idle_since = None;
                turn.submitted = true;
                turn.prompt_hashes = prompt_hashes;
                turn.prompt_before = prompt_before;
                turn.listed = listed;
            }
        }
    }
    let _ = sync_persisted_turns(&mut state, &active_turns, &cursors, &outbound_queue);
    result
}

fn poll_updates_loop(
    bot: BotClient,
    mut next_offset: Option<i64>,
    timeout_secs: u64,
    error_backoff: Duration,
    tx: mpsc::Sender<Vec<Value>>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Relaxed) && !terminating() {
        match get_updates_long_poll(&bot, next_offset, timeout_secs) {
            Ok(updates) => {
                if let Some(max_id) = updates.iter().filter_map(|u| u["update_id"].as_i64()).max() {
                    next_offset = Some(max_id.saturating_add(1));
                }
                if !updates.is_empty() && tx.send(updates).is_err() {
                    break;
                }
            }
            Err(err) => {
                if stop.load(Ordering::Relaxed) || terminating() {
                    break;
                }
                eprintln!("vendetta-telegram-group: getUpdates error: {err:#}");
                if vendetta_telegram_bot::api::wait_until(Instant::now() + error_backoff, &stop)
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn actions_worker<A: WorkerClient>(
    actions: A,
    bot: BotClient,
    mut media_cache: PhotoCache,
    rx: mpsc::Receiver<ActionJob>,
    tx: mpsc::Sender<ActionOutcome>,
    typing_interval: Duration,
    resume_wait: Duration,
    resume_poll: Duration,
    stop: Arc<AtomicBool>,
) {
    while let Ok(job) = rx.recv() {
        if stop.load(Ordering::Relaxed) || terminating() {
            break;
        }
        match job {
            ActionJob::DeliverPrompt {
                chat_id,
                thread_id,
                message_id,
                binding,
                prompt_text,
                media,
                target_key,
                needs_resume,
                already_baselined,
            } => {
                let outcome = execute_deliver_prompt(
                    &actions,
                    &bot,
                    &mut media_cache,
                    chat_id,
                    thread_id,
                    message_id,
                    &binding,
                    &prompt_text,
                    &media,
                    &target_key,
                    needs_resume,
                    already_baselined,
                    typing_interval,
                    resume_wait,
                    resume_poll,
                    &stop,
                );
                if tx.send(outcome).is_err() {
                    break;
                }
            }
        }
    }
}

enum WaitError {
    Rejected(String),
    Failed(String),
}

#[allow(clippy::too_many_arguments)]
fn wait_for_resumed_ready(
    actions: &dyn WorkerClient,
    bot: &BotClient,
    chat_id: i64,
    thread_id: Option<i64>,
    target_key: &str,
    deadline: Instant,
    typing_interval: Duration,
    resume_poll: Duration,
    last_typing_at: &mut Instant,
    stop: &AtomicBool,
) -> std::result::Result<AgentInfo, WaitError> {
    loop {
        if stop.load(Ordering::Relaxed) || terminating() {
            return Err(WaitError::Failed("Plugin is stopping".into()));
        }
        if last_typing_at.elapsed() >= typing_interval {
            let _ = bot.send_chat_action(chat_id, thread_id, "typing");
            *last_typing_at = Instant::now();
        }
        let list = worker_request(actions, &ListAgents {}, RPC_TIMEOUT)
            .map_err(|err| WaitError::Failed(format!("{err:#}")))?;
        if let Some(found) = list
            .agents
            .into_iter()
            .find(|a| a.conversation_key == target_key)
        {
            if found.state == State::Approval {
                return Err(WaitError::Rejected("approval".into()));
            }
            if found.question_pending {
                return Err(WaitError::Rejected("question_pending".into()));
            }
            if found.state == State::Running {
                return Err(WaitError::Rejected("working".into()));
            }
            let checked = actions
                .call_timeout(
                    "read_agent",
                    json!({"id": found.id, "lines": 1, "check_input": true}),
                    RPC_TIMEOUT,
                )
                .map_err(|err| WaitError::Failed(format!("{err:#}")))?;
            match resumed_agent_readiness(
                found.state,
                found.question_pending,
                false,
                &checked,
                &found.id,
            )
            .map_err(|err| WaitError::Failed(format!("{err:#}")))?
            {
                ResumedReadiness::Ready => return Ok(found),
                ResumedReadiness::Blocked(reason) => return Err(WaitError::Rejected(reason)),
                ResumedReadiness::Pending => {}
            }
        }
        if Instant::now() >= deadline {
            return Err(WaitError::Rejected("unknown_state".into()));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        thread::sleep(resume_poll.min(remaining));
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_deliver_prompt(
    actions: &dyn WorkerClient,
    bot: &BotClient,
    media_cache: &mut PhotoCache,
    chat_id: i64,
    thread_id: Option<i64>,
    message_id: i64,
    binding: &GroupBinding,
    prompt_text: &str,
    media: &InboundMedia,
    target_key: &str,
    needs_resume: bool,
    already_baselined: bool,
    typing_interval: Duration,
    resume_wait: Duration,
    resume_poll: Duration,
    stop: &AtomicBool,
) -> ActionOutcome {
    let fail = |error: String| ActionOutcome::Failed {
        chat_id,
        message_id,
        conversation_key: target_key.to_owned(),
        error,
    };
    let reject = |reason: String| ActionOutcome::Rejected {
        chat_id,
        message_id,
        conversation_key: target_key.to_owned(),
        reason,
    };

    let mut last_typing_at = Instant::now();
    let (mut live_agent, resume_deadline) = if needs_resume {
        let hist = match worker_request(
            actions,
            &ListHistory {
                limit: None,
                conversation_key: Some(target_key.to_owned()),
                conversation_keys: Vec::new(),
            },
            RPC_TIMEOUT,
        ) {
            Ok(list) => list,
            Err(err) => return fail(format!("{err:#}")),
        };
        let Some(entry) = hist
            .entries
            .into_iter()
            .find(|e| e.conversation_key == target_key)
        else {
            return fail("Conversation is no longer available to resume".into());
        };
        let _ = bot.send_chat_action(chat_id, thread_id, "typing");
        last_typing_at = Instant::now();
        if let Err(err) = worker_request(actions, &ResumeAgent { id: entry.id }, RPC_TIMEOUT) {
            return fail(format!("Could not resume agent: {err:#}"));
        }
        let deadline = Instant::now() + resume_wait;
        match wait_for_resumed_ready(
            actions,
            bot,
            chat_id,
            thread_id,
            target_key,
            deadline,
            typing_interval,
            resume_poll,
            &mut last_typing_at,
            stop,
        ) {
            Ok(found) => (found, Some(deadline)),
            Err(WaitError::Rejected(reason)) => return reject(reason),
            Err(WaitError::Failed(error)) => return fail(error),
        }
    } else {
        let list = match worker_request(actions, &ListAgents {}, RPC_TIMEOUT) {
            Ok(list) => list,
            Err(err) => return fail(format!("{err:#}")),
        };
        let Some(found) = list
            .agents
            .into_iter()
            .find(|a| a.conversation_key == target_key)
        else {
            return fail("Bound agent is no longer live".into());
        };
        (found, None)
    };

    let baseline_cursor = if !already_baselined {
        match worker_request(
            actions,
            &ReadAgentMessages {
                id: live_agent.id.clone(),
                cursor: None,
                since_start: false,
                load_images: false,
            },
            RPC_TIMEOUT,
        ) {
            Ok(resp) if resp.supported => Some(resp.cursor),
            Ok(_) => None,
            Err(err) => return fail(format!("{err:#}")),
        }
    } else {
        None
    };

    let final_prompt = match prepare_prompt_with_media(bot, media_cache, prompt_text, media) {
        Ok(prompt) => prompt,
        Err(err) => return fail(format!("Failed to download media: {err:#}")),
    };

    // The listing first: a prompt sent between the two reads is then counted as a copy before
    // the group's, and the group's replies are dropped rather than another's posted.
    let listed_before = listed_before(actions, target_key);
    let prompt_before = prompt_before(actions, &live_agent.id);

    // Never retry an uncertain plugin_prompt! Only a clean preflight
    // `unknown_state` right after a resume is retryable within the deadline.
    loop {
        let agent_id = live_agent.id.clone();
        match worker_request(
            actions,
            &PluginPrompt {
                id: live_agent.id.clone(),
                text: final_prompt.clone(),
                label: binding.label.clone(),
                require_idle: true,
            },
            RPC_TIMEOUT,
        ) {
            Ok(receipt) if receipt.submitted => {
                return ActionOutcome::Submitted {
                    chat_id,
                    thread_id,
                    message_id,
                    conversation_key: target_key.to_owned(),
                    agent_id,
                    baseline_cursor,
                    prompt_hashes: prompt_hashes(&final_prompt),
                    prompt_before,
                    listed: Listed {
                        id: receipt.prompt.clone(),
                        before: listed_before.clone(),
                    },
                };
            }
            Ok(receipt) => {
                let is_unknown_state = receipt.reason.as_deref() == Some("unknown_state")
                    || receipt.message.as_deref() == Some("unknown_state");
                let reason = receipt
                    .message
                    .or(receipt.reason)
                    .unwrap_or_else(|| "rejected".into());
                if needs_resume
                    && is_unknown_state
                    && let Some(deadline) = resume_deadline
                    && Instant::now() < deadline
                {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if !remaining.is_zero() {
                        thread::sleep(resume_poll.min(remaining));
                    }
                    match wait_for_resumed_ready(
                        actions,
                        bot,
                        chat_id,
                        thread_id,
                        target_key,
                        deadline,
                        typing_interval,
                        resume_poll,
                        &mut last_typing_at,
                        stop,
                    ) {
                        Ok(refreshed) => {
                            live_agent = refreshed;
                            continue;
                        }
                        Err(WaitError::Rejected(r)) => return reject(r),
                        Err(WaitError::Failed(error)) => return fail(error),
                    }
                }
                return reject(reason);
            }
            Err(err) if uncertain(&err) => {
                return ActionOutcome::Uncertain {
                    chat_id,
                    message_id,
                    conversation_key: target_key.to_owned(),
                };
            }
            Err(err) => return fail(format!("{err:#}")),
        }
    }
}

fn prepare_prompt_with_media(
    bot: &BotClient,
    media_cache: &mut PhotoCache,
    base_text: &str,
    media: &InboundMedia,
) -> Result<String> {
    if media.is_empty() {
        return Ok(base_text.to_owned());
    }
    ensure!(
        media.photos.len() <= 10,
        "At most 10 photos are allowed per prompt"
    );
    ensure!(
        media.documents.len() <= 10,
        "At most 10 documents are allowed per prompt"
    );

    let mut doc_entries = Vec::new();
    let mut doc_bytes = 0usize;
    for doc in &media.documents {
        if let Some(size) = doc.document.size {
            ensure!(
                size <= MAX_DOCUMENT_BYTES as u64,
                "Document exceeds the 20 MiB limit"
            );
        }
        let bytes = bot.download_file(
            &doc.document.id,
            &doc.document.unique_id,
            doc.document.size,
            MAX_DOCUMENT_BYTES,
            true,
        )?;
        doc_bytes = doc_bytes.saturating_add(bytes.len());
        ensure!(
            doc_bytes <= MAX_COMBINED_DOCUMENT_BYTES,
            "Documents exceed the combined 40 MiB limit"
        );
        let path = media_cache.put_document(&bytes, doc.document.file_name.as_deref())?;
        doc_entries.push(vendetta_chat_router::document_entry(
            &doc.label,
            doc.document.file_name.as_deref(),
            doc.document.mime_type.as_deref(),
            doc.caption.as_deref(),
            &path,
        )?);
    }

    for voice in &media.voices {
        let bytes = bot.download_file(
            &voice.id,
            &voice.unique_id,
            voice.size,
            MAX_VOICE_DOWNLOAD,
            false,
        )?;
        let path = media_cache.put_document(&bytes, Some("voice.ogg"))?;
        doc_entries.push(vendetta_chat_router::document_entry(
            "Voice note",
            Some("voice.ogg"),
            Some("audio/ogg"),
            None,
            &path,
        )?);
    }

    let mut prompt = if doc_entries.is_empty() {
        base_text.to_owned()
    } else {
        vendetta_chat_router::with_documents(&doc_entries, base_text)
    };

    let mut img_bytes = 0usize;
    for photo in &media.photos {
        if let Some(size) = photo.size {
            ensure!(
                size <= MAX_IMAGE_BYTES as u64,
                "Photo exceeds the 8 MiB limit"
            );
        }
        let bytes = bot.download_file(
            &photo.id,
            &photo.unique_id,
            photo.size,
            MAX_IMAGE_BYTES,
            true,
        )?;
        let image = Image::from_bytes(bytes)?;
        img_bytes = img_bytes.saturating_add(image.bytes().len());
        ensure!(
            img_bytes <= MAX_COMBINED_IMAGE_BYTES,
            "Photos exceed the combined 16 MiB limit"
        );
        let path = media_cache.put(&image)?;
        prompt = vendetta_protocol::with_photo_file(&prompt, &path);
    }

    Ok(prompt)
}

/// A member's message waiting for its agent, kept in memory only: prompts are never persisted,
/// so a restart drops what still waits.
#[derive(Clone, Debug)]
struct GroupPrompt {
    chat_id: i64,
    thread_id: Option<i64>,
    message_id: i64,
    text: String,
    media: InboundMedia,
    /// How often the worker refused it although the agent was listed ready.
    refusals: u8,
}

/// Members' messages waiting per group while its agent is busy, and each one handed to the
/// actions thread until its outcome comes back, so a refusal puts it back in line.
#[derive(Default)]
struct Waiting {
    queues: HashMap<i64, VecDeque<GroupPrompt>>,
    sent: HashMap<String, GroupPrompt>,
    /// Groups whose agent refused a message although listed ready: theirs wait for a fresh list.
    held: HashSet<i64>,
}

const MAX_WAITING_PER_GROUP: usize = 20;
const MAX_REFUSALS: u8 = 3;
const OWNER_NOTE_TIMEOUT: Duration = Duration::from_secs(2);

/// Tells the owner, never the group, about what kept a member's message from its agent: an alert
/// in the agent's chat when one is known, else the root chat.
fn tell_owner(feed: &dyn WorkerClient, agent: Option<&str>, note: &str) {
    eprintln!("vendetta-telegram-group: {note}");
    let mut text: String = note.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > 300 {
        text = text.chars().take(299).collect::<String>() + "…";
    }
    if let Err(err) = feed.call_timeout(
        "alert",
        json!({"text": text, "agent": agent}),
        OWNER_NOTE_TIMEOUT,
    ) {
        eprintln!("vendetta-telegram-group: could not alert the owner: {err:#}");
    }
}

/// Whether a new message to this binding must wait: its agent is working, waiting on the owner or
/// a usage limit's reset, in a state not yet known, or still on a group turn that has not finished.
fn binding_busy(
    status: &BindingStatus,
    resolved: &ResolvedBindings,
    active_turns: &HashMap<String, GroupTurn>,
) -> bool {
    let BindingStatus::Exact(target) = status else {
        return false;
    };
    if resolved.conflicted_keys.contains(target.conversation_key()) {
        return false;
    }
    let live_busy = match target {
        TargetAgent::Live(agent) => {
            agent_is_busy_or_waiting(agent)
                || matches!(agent.state, State::Limited | State::Unknown)
        }
        TargetAgent::History(_) => false,
    };
    live_busy
        || active_turns
            .get(target.conversation_key())
            .is_some_and(|t| !(t.submitted && t.seen_busy))
}

/// Sends a member's message to the group's agent, or puts it in line behind the ones waiting
/// while the agent is busy: the group sees only a reaction, never why.
#[allow(clippy::too_many_arguments)]
fn submit_group_prompt(
    feed: &dyn WorkerClient,
    bot: &BotClient,
    binding: &GroupBinding,
    status: &BindingStatus,
    resolved: &ResolvedBindings,
    cursors: &HashMap<String, String>,
    in_flight_keys: &mut HashSet<String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    waiting: &mut Waiting,
    action_tx: &mpsc::Sender<ActionJob>,
    prompt: GroupPrompt,
) {
    let queued = waiting.queues.get(&prompt.chat_id).map_or(0, VecDeque::len);
    if queued == 0 && !binding_busy(status, resolved, active_turns) {
        start_group_prompt(
            feed,
            bot,
            binding,
            status,
            resolved,
            cursors,
            in_flight_keys,
            active_turns,
            waiting,
            action_tx,
            prompt,
        );
        return;
    }
    if queued >= MAX_WAITING_PER_GROUP {
        let _ = bot.set_message_reaction(prompt.chat_id, prompt.message_id, "👎", false);
        let agent = match status {
            BindingStatus::Exact(target) => Some(target.conversation_key()),
            _ => None,
        };
        tell_owner(
            feed,
            agent,
            &format!(
                "Telegram group {}: {MAX_WAITING_PER_GROUP} messages already wait for the busy agent; a member's message was dropped.",
                prompt.chat_id
            ),
        );
        return;
    }
    let _ = bot.set_message_reaction(prompt.chat_id, prompt.message_id, "👀", false);
    waiting
        .queues
        .entry(prompt.chat_id)
        .or_default()
        .push_back(prompt);
}

/// Hands each group's oldest waiting message to its agent once the agent is free: not listed
/// busy, and no group turn of its own still open. Its transcript is read afresh just before the
/// message goes, so what the agent wrote for the owner meanwhile never counts as the group's reply.
#[allow(clippy::too_many_arguments)]
fn release_waiting(
    feed: &dyn WorkerClient,
    bot: &BotClient,
    settings: &Settings,
    resolved: &ResolvedBindings,
    cursors: &mut HashMap<String, String>,
    in_flight_keys: &mut HashSet<String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    waiting: &mut Waiting,
    action_tx: &mpsc::Sender<ActionJob>,
) {
    let chats: Vec<i64> = waiting.queues.keys().copied().collect();
    for chat_id in chats {
        let Some((binding, status)) = find_binding_with_status(settings, resolved, chat_id) else {
            waiting.queues.remove(&chat_id);
            continue;
        };
        // A binding matching no agent, several, or a conflicting one: wait until it is one again.
        let BindingStatus::Exact(target) = status else {
            continue;
        };
        let key = target.conversation_key();
        if waiting.held.contains(&chat_id)
            || resolved.conflicted_keys.contains(key)
            || binding_busy(status, resolved, active_turns)
            || active_turns.contains_key(key)
            || in_flight_keys.contains(key)
        {
            continue;
        }
        if waiting.queues.get(&chat_id).is_some_and(|q| !q.is_empty()) {
            cursors.remove(key);
        }
        let Some(queue) = waiting.queues.get_mut(&chat_id) else {
            continue;
        };
        let Some(prompt) = queue.pop_front() else {
            waiting.queues.remove(&chat_id);
            continue;
        };
        if queue.is_empty() {
            waiting.queues.remove(&chat_id);
        }
        start_group_prompt(
            feed,
            bot,
            binding,
            status,
            resolved,
            cursors,
            in_flight_keys,
            active_turns,
            waiting,
            action_tx,
            prompt,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn start_group_prompt(
    feed: &dyn WorkerClient,
    bot: &BotClient,
    binding: &GroupBinding,
    status: &BindingStatus,
    resolved: &ResolvedBindings,
    cursors: &HashMap<String, String>,
    in_flight_keys: &mut HashSet<String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    waiting: &mut Waiting,
    action_tx: &mpsc::Sender<ActionJob>,
    prompt: GroupPrompt,
) {
    let chat_id = prompt.chat_id;
    let problem = match status {
        BindingStatus::Exact(target)
            if !resolved.conflicted_keys.contains(target.conversation_key()) =>
        {
            let target_key = target.conversation_key().to_owned();
            let needs_resume = !target.is_live();
            let already_baselined = cursors.contains_key(&target_key);
            in_flight_keys.insert(target_key.clone());
            active_turns.insert(
                target_key.clone(),
                GroupTurn {
                    chat_id,
                    thread_id: prompt.thread_id,
                    reply_to_message_id: Some(prompt.message_id),
                    idle_since: None,
                    last_typing_at: None,
                    submitted: false,
                    seen_busy: false,
                    replied: false,
                    started_ms: now_ms(),
                    prompt_hashes: Vec::new(),
                    prompt_before: None,
                    listed: Listed::default(),
                    read_deferred_at: None,
                },
            );
            waiting.sent.insert(target_key.clone(), prompt.clone());
            let _ = action_tx.send(ActionJob::DeliverPrompt {
                chat_id,
                thread_id: prompt.thread_id,
                message_id: prompt.message_id,
                binding: binding.clone(),
                prompt_text: prompt.text,
                media: prompt.media,
                target_key,
                needs_resume,
                already_baselined,
            });
            return;
        }
        BindingStatus::Exact(_) | BindingStatus::Conflicted(_) => {
            "its binding conflicts with another group's; resolve the conflict in config.toml"
                .to_owned()
        }
        BindingStatus::None => "no agent matches its binding".to_owned(),
        BindingStatus::Ambiguous(count) => {
            format!("its binding matches {count} agents; narrow the title or id")
        }
        BindingStatus::Invalid(err) => format!("its binding is invalid: {err}"),
    };
    let _ = bot.set_message_reaction(chat_id, prompt.message_id, "👎", false);
    tell_owner(
        feed,
        None,
        &format!("Telegram group {chat_id}: a member's message reached no agent, as {problem}."),
    );
}

#[allow(clippy::too_many_arguments)]
fn flush_pending_albums(
    feed: &dyn WorkerClient,
    bot: &BotClient,
    settings: &Settings,
    resolved: &ResolvedBindings,
    cursors: &HashMap<String, String>,
    pending_albums: &mut HashMap<AlbumKey, PendingAlbum>,
    in_flight_keys: &mut HashSet<String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    waiting: &mut Waiting,
    outbound_queue: &mut VecDeque<PendingSend>,
    action_tx: &mpsc::Sender<ActionJob>,
    album_quiet: Duration,
    album_deadline: Duration,
    now: Instant,
) {
    let ready_keys: Vec<AlbumKey> = pending_albums
        .iter()
        .filter(|(_, album)| {
            now.duration_since(album.last) >= album_quiet
                || now.duration_since(album.first) >= album_deadline
        })
        .map(|(k, _)| k.clone())
        .collect();

    for key in ready_keys {
        let Some(album) = pending_albums.remove(&key) else {
            continue;
        };
        let Some(message_id) = album.addressed_message_id else {
            // Unaddressed album in the group: discard without downloading.
            continue;
        };
        let (chat_id, thread_id, _, _) = key;
        let Some((binding, status)) = find_binding_with_status(settings, resolved, chat_id) else {
            continue;
        };
        if album.members.len() > 10 {
            let _ = bot.set_message_reaction(chat_id, message_id, "👎", false);
            enqueue_plain(
                outbound_queue,
                chat_id,
                thread_id,
                Some(message_id),
                "The album exceeds ten items; nothing was submitted.",
            );
            continue;
        }
        let sender = album
            .members
            .first()
            .map(|m| m.sender.as_str())
            .unwrap_or("user");
        let captions: Vec<&str> = album
            .members
            .iter()
            .map(|m| m.caption.as_str())
            .filter(|c| !c.is_empty())
            .collect();
        let combined_caption = captions.join("\n");
        let quoted = album.members.iter().find_map(|m| m.quoted_reply.as_deref());

        let mut media = InboundMedia::default();
        if let Some(rp) = album.members.iter().find_map(|m| m.reply_photo.clone()) {
            media.photos.push(rp);
        }
        if let Some(rd) = album.members.iter().find_map(|m| m.reply_document.clone()) {
            let reply_caption = album.members.iter().find_map(|m| m.reply_caption.clone());
            media.documents.push(crate::telegram_io::GroupDocument {
                label: "Quoted document".into(),
                document: rd,
                caption: reply_caption,
            });
        }
        for (idx, member) in album.members.iter().enumerate() {
            if let Some(photo) = &member.photo {
                media.photos.push(photo.clone());
            }
            if let Some(doc) = &member.document {
                media.documents.push(crate::telegram_io::GroupDocument {
                    label: format!("Album member {} document", idx + 1),
                    document: doc.clone(),
                    caption: (!member.caption.is_empty()).then(|| member.caption.clone()),
                });
            }
        }
        if media.photos.len() > 10 || media.documents.len() > 10 {
            let _ = bot.set_message_reaction(chat_id, message_id, "👎", false);
            enqueue_plain(
                outbound_queue,
                chat_id,
                thread_id,
                Some(message_id),
                "The album and references exceed ten attachments; nothing was submitted.",
            );
            continue;
        }
        let prompt_text = format_group_prompt(sender, &combined_caption, quoted, !media.is_empty());
        let msg_id = if message_id > 0 {
            message_id
        } else {
            album.first_message_id
        };
        submit_group_prompt(
            feed,
            bot,
            binding,
            status,
            resolved,
            cursors,
            in_flight_keys,
            active_turns,
            waiting,
            action_tx,
            GroupPrompt {
                chat_id,
                thread_id,
                message_id: msg_id,
                text: prompt_text,
                media,
                refusals: 0,
            },
        );
    }
}

fn all_bindings(settings: &Settings) -> Vec<&GroupBinding> {
    settings.groups.iter().collect()
}

fn resolve_current(
    settings: &Settings,
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> ResolvedBindings {
    let bindings = all_bindings(settings);
    resolve_all_bindings(&bindings, agents, history)
}

fn find_binding(settings: &Settings, chat_id: i64) -> Option<&GroupBinding> {
    all_bindings(settings)
        .into_iter()
        .find(|b| b.chat_id == chat_id)
}

fn find_binding_with_status<'a>(
    settings: &'a Settings,
    resolved: &'a ResolvedBindings,
    chat_id: i64,
) -> Option<(&'a GroupBinding, &'a BindingStatus)> {
    all_bindings(settings)
        .into_iter()
        .zip(resolved.per_binding.iter())
        .find(|(b, _)| b.chat_id == chat_id)
}

fn fetch_agents(client: &dyn WorkerClient) -> Result<Vec<AgentInfo>> {
    Ok(worker_request(client, &ListAgents {}, RPC_TIMEOUT)?.agents)
}

fn fetch_history(
    client: &dyn WorkerClient,
    settings: &Settings,
    heartbeat: &Heartbeat,
) -> Result<Vec<HistoryListing>> {
    heartbeat.beat();
    let mut entries = worker_request(
        client,
        &ListHistory {
            limit: Some(HISTORY_LIMIT),
            conversation_key: None,
            conversation_keys: Vec::new(),
        },
        RPC_TIMEOUT,
    )?
    .entries;

    let mut seen: HashSet<String> = entries.iter().map(|e| e.conversation_key.clone()).collect();
    let missing_keys: Vec<String> = all_bindings(settings)
        .into_iter()
        .filter(|b| b.auto_resume)
        .filter_map(|b| b.id.as_deref())
        .filter(|id| id.starts_with("vendetta:") && !seen.contains(*id))
        .map(str::to_owned)
        .collect();

    if !missing_keys.is_empty() {
        heartbeat.beat();
        let extra = worker_request(
            client,
            &ListHistory {
                limit: None,
                conversation_key: None,
                conversation_keys: missing_keys,
            },
            RPC_TIMEOUT,
        )?
        .entries;
        for entry in extra {
            heartbeat.beat();
            if seen.insert(entry.conversation_key.clone()) {
                entries.push(entry);
            }
        }
    }
    Ok(entries)
}

fn sync_baselines(
    feed: &dyn WorkerClient,
    agents: &[AgentInfo],
    resolved: &ResolvedBindings,
    in_flight_keys: &HashSet<String>,
    cursors: &mut HashMap<String, String>,
    heartbeat: &Heartbeat,
) {
    let mut baseline_targets: Vec<&AgentInfo> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();

    for status in &resolved.per_binding {
        if let BindingStatus::Exact(TargetAgent::Live(agent)) = status
            && !agent.conversation_key.is_empty()
            && seen.insert(agent.conversation_key.as_str())
        {
            baseline_targets.push(agent);
        }
    }
    for agent in agents {
        if !agent.conversation_key.is_empty()
            && resolved.conflicted_keys.contains(&agent.conversation_key)
            && seen.insert(agent.conversation_key.as_str())
        {
            baseline_targets.push(agent);
        }
    }

    for agent in baseline_targets {
        heartbeat.beat();
        let key = &agent.conversation_key;
        if !cursors.contains_key(key) && !in_flight_keys.contains(key) {
            match worker_request(
                feed,
                &ReadAgentMessages {
                    id: agent.id.clone(),
                    cursor: None,
                    since_start: false,
                    load_images: false,
                },
                RPC_TIMEOUT,
            ) {
                Ok(resp) if resp.supported => {
                    cursors.insert(key.clone(), resp.cursor);
                }
                Ok(_) => {}
                Err(err) => {
                    eprintln!("vendetta-telegram-group: baseline read_agent_messages: {err:#}");
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver_new_replies(
    feed: &dyn WorkerClient,
    outbound_queue: &mut VecDeque<PendingSend>,
    agents: &[AgentInfo],
    resolved: &ResolvedBindings,
    resync: bool,
    transcript_processes: &HashSet<String>,
    cursors: &mut HashMap<String, String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    heartbeat: &Heartbeat,
    read_retry: Duration,
) {
    let mut processed_keys: HashSet<String> = HashSet::new();

    for status in &resolved.per_binding {
        heartbeat.beat();
        match status {
            BindingStatus::Exact(TargetAgent::Live(agent)) => {
                if !resync && !transcript_processes.contains(&agent.process_key) {
                    continue;
                }
                let key = &agent.conversation_key;
                if key.is_empty() {
                    eprintln!(
                        "vendetta-telegram-group: skipping transcript event for agent {} (process {}): empty conversation_key",
                        agent.id, agent.process_key
                    );
                    continue;
                }
                if !processed_keys.insert(key.clone()) {
                    continue;
                }
                // A turn waiting to read again does so on its own schedule.
                if active_turns
                    .get(key)
                    .and_then(|turn| turn.read_deferred_at)
                    .is_some_and(|at| at.elapsed() < read_retry)
                {
                    continue;
                }
                deliver_for_conversation(
                    feed,
                    outbound_queue,
                    key,
                    &agent.id,
                    Path::new(&agent.cwd),
                    agent.sandbox.is_some(),
                    agent_is_busy_or_waiting(agent),
                    resolved.conflicted_keys.contains(key),
                    cursors,
                    active_turns,
                    heartbeat,
                );
            }
            BindingStatus::Exact(TargetAgent::History(entry)) if resync => {
                let key = &entry.conversation_key;
                if key.is_empty()
                    || !active_turns.contains_key(key)
                    || !processed_keys.insert(key.clone())
                {
                    continue;
                }
                deliver_for_conversation(
                    feed,
                    outbound_queue,
                    key,
                    &entry.id,
                    Path::new(&entry.entry.cwd),
                    entry.sandbox.is_some(),
                    false,
                    resolved.conflicted_keys.contains(key),
                    cursors,
                    active_turns,
                    heartbeat,
                );
            }
            _ => {}
        }
    }

    for agent in agents {
        heartbeat.beat();
        let key = &agent.conversation_key;
        if key.is_empty() || !resolved.conflicted_keys.contains(key) {
            continue;
        }
        if !resync && !transcript_processes.contains(&agent.process_key) {
            continue;
        }
        if !processed_keys.insert(key.clone()) {
            continue;
        }
        deliver_for_conversation(
            feed,
            outbound_queue,
            key,
            &agent.id,
            Path::new(&agent.cwd),
            agent.sandbox.is_some(),
            agent_is_busy_or_waiting(agent),
            true,
            cursors,
            active_turns,
            heartbeat,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver_for_conversation(
    feed: &dyn WorkerClient,
    outbound_queue: &mut VecDeque<PendingSend>,
    key: &str,
    agent_id: &str,
    agent_cwd: &Path,
    is_sandboxed: bool,
    is_busy_or_waiting: bool,
    is_conflicted: bool,
    cursors: &mut HashMap<String, String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    heartbeat: &Heartbeat,
) {
    let Some(mut cursor) = cursors.get(key).cloned() else {
        eprintln!("vendetta-telegram-group: skipping reply delivery for {key}: no baseline cursor");
        return;
    };
    let mut collected = Vec::new();
    for _ in 0..MAX_TRANSCRIPT_PAGES {
        heartbeat.beat();
        let resp = match worker_request(
            feed,
            &ReadAgentMessages {
                id: agent_id.to_owned(),
                cursor: Some(cursor.clone()),
                since_start: false,
                load_images: false,
            },
            RPC_TIMEOUT,
        ) {
            Ok(resp) => resp,
            Err(err) => {
                eprintln!("vendetta-telegram-group: read_agent_messages error: {err:#}");
                break;
            }
        };
        if !resp.supported {
            break;
        }
        cursor = resp.cursor;
        if resp.reset {
            // Cursor reset to transcript end; do not replay old entries.
            eprintln!(
                "vendetta-telegram-group: transcript cursor reset for {key}; skipping replay of older messages"
            );
            break;
        }
        collected.extend(resp.messages);
        if !resp.has_more {
            break;
        }
    }
    if is_conflicted {
        cursors.insert(key.to_owned(), cursor);
        if !collected.is_empty() || active_turns.contains_key(key) {
            eprintln!(
                "vendetta-telegram-group: dropping {} reply message(s) for {key}: group binding is conflicted",
                collected.len()
            );
        }
        active_turns.remove(key);
        return;
    }

    // Replies past a later prompt answer that prompt, not the group. Until the transcript says
    // which these are, they stay unread and the turn reads them again.
    let group_replies = match active_turns.get_mut(key) {
        Some(turn) if !collected.is_empty() && !turn.prompt_hashes.is_empty() => {
            // Only final replies name a place in history; a tool's images don't.
            let finals: Vec<String> = reply_anchors_of(&collected)
                .into_iter()
                .filter_map(|(anchor, is_final)| is_final.then_some(anchor))
                .collect();
            match group_replies(feed, key, agent_id, turn, &finals, heartbeat) {
                GroupReplies::Unknown => {
                    turn.read_deferred_at = Some(Instant::now());
                    return;
                }
                GroupReplies::Known { only, earlier } => Some((only, earlier)),
            }
        }
        _ => None,
    };
    // Always advance the cursor so non-group owner turns or conflicted-period
    // messages do not sit unread.
    cursors.insert(key.to_owned(), cursor);

    if collected.is_empty() {
        return;
    }

    // Only enqueue/send replies when the turn was started from a Telegram group.
    let Some(turn) = active_turns.get_mut(key) else {
        eprintln!(
            "vendetta-telegram-group: skipping {} reply message(s) for {key}: no active group turn",
            collected.len()
        );
        return;
    };

    turn.read_deferred_at = None;
    let anchors = reply_anchors_of(&collected);
    let mut held_back = 0;
    for (msg, (anchor, _)) in collected.into_iter().zip(anchors) {
        heartbeat.beat();
        if let Some((only, earlier)) = &group_replies
            && (earlier.contains(&anchor)
                || only.as_ref().is_some_and(|only| !only.contains(&anchor)))
        {
            held_back += 1;
            continue;
        }
        let msg_id = msg.id;
        let mut body = msg.text;
        if body.trim().is_empty()
            && let Some(reference) = msg.final_reference
            && let Ok(full) = worker_request(feed, &ReadFinal { reference }, RPC_TIMEOUT)
        {
            body = full.text;
        }
        if body.trim().is_empty() {
            eprintln!("vendetta-telegram-group: skipping empty reply message {msg_id} for {key}");
            continue;
        }
        let reply_anchor = turn.reply_to_message_id;
        let chunks = render_markdown_default(&body);
        let mut sent_any = false;
        if chunks.iter().any(|c| !c.text.trim().is_empty()) {
            enqueue_chunks(
                outbound_queue,
                turn.chat_id,
                turn.thread_id,
                reply_anchor,
                chunks,
            );
            turn.reply_to_message_id = None;
            turn.replied = true;
            sent_any = true;
        }
        if enqueue_reply_media(
            outbound_queue,
            turn.chat_id,
            turn.thread_id,
            reply_anchor,
            &body,
            agent_cwd,
            is_sandboxed,
        ) {
            turn.reply_to_message_id = None;
            turn.replied = true;
            sent_any = true;
        }
        if !sent_any {
            eprintln!(
                "vendetta-telegram-group: skipping reply message {msg_id} for {key}: rendered to empty text and no media"
            );
        }
    }

    if held_back > 0 {
        eprintln!(
            "vendetta-telegram-group: not posting {held_back} reply message(s) for {key}: they answer another prompt"
        );
    }
    // A prompt after the group's ends its turn, as a finished reply does.
    let later_prompt = group_replies.is_some_and(|(only, _)| only.is_some());
    if later_prompt || !is_busy_or_waiting && turn.replied {
        active_turns.remove(key);
    }
}

/// The `prompt_hash`es a prompt can show as in a transcript: as sent, and with lines that
/// could pass for a sender line quoted, as a sandbox's agent gets it.
fn prompt_hashes(prompt: &str) -> Vec<String> {
    let mut hashes = vec![vendetta_protocol::reference::prompt_hash(prompt)];
    let escaped = vendetta_protocol::reference::prompt_hash(
        &vendetta_protocol::sharing::escape_sender_lines(prompt),
    );
    if escaped != hashes[0] {
        hashes.push(escaped);
    }
    hashes
}

/// Which replies a group turn's transcript gives the group.
enum GroupReplies {
    Known {
        /// With a prompt after the group's, the anchors of the replies between the two, the
        /// only ones that are the group's; none while nothing follows it.
        only: Option<HashSet<String>>,
        /// Anchors of replies to prompts before the group's.
        earlier: HashSet<String>,
    },
    /// The transcript can't say yet: unreadable, or the group's prompt not in it.
    Unknown,
}

/// History entries read first; a group prompt further back reads the most there are.
const HISTORY_READS: [usize; 2] = [8, 60];

fn is_prompt(entry: &HistoryMessage) -> bool {
    entry.owner && !entry.response && !entry.thinking
}

fn reply_anchors(entries: &[HistoryMessage]) -> HashSet<String> {
    entries
        .iter()
        .filter(|entry| !entry.owner && !entry.response)
        .filter_map(|entry| entry.anchor.clone())
        .collect()
}

/// The newest prompt the transcript shows, read just before the group's prompt is sent.
fn prompt_before(client: &dyn WorkerClient, agent_id: &str) -> Option<PromptBefore> {
    let history = worker_request(
        client,
        &ReadAgentHistory {
            id: agent_id.to_owned(),
            limit: Some(HISTORY_READS[0]),
            responses: false,
            reasoning: false,
            hidden: true,
        },
        RPC_TIMEOUT,
    )
    .ok()
    .filter(|history| history.supported)?;
    match history.messages.iter().rev().find(|entry| is_prompt(entry)) {
        Some(entry) => Some(PromptBefore::Key(entry.key)),
        None if history.messages.len() < HISTORY_READS[0] => Some(PromptBefore::None),
        None => None,
    }
}

/// The `prompt_hash` of a prompt as a transcript shows it, without a shared chat's sender line.
fn shown_hash(entry: &HistoryMessage) -> String {
    let text = vendetta_protocol::sharing::read_sender(&entry.text)
        .map_or(entry.text.as_str(), |(_, rest)| rest);
    vendetta_protocol::reference::prompt_hash(text)
}

/// A `prompts` id's place in the order the worker took prompts: its start, then its count.
fn listed_order(id: &str) -> Option<(u64, u64)> {
    let (epoch, count) = id.split_once('-')?;
    Some((u64::from_str_radix(epoch, 16).ok()?, count.parse().ok()?))
}

/// The newest id the worker's `prompts` listing has for the conversation, read just before the
/// group's prompt is sent.
fn listed_before(client: &dyn WorkerClient, key: &str) -> Option<ListedBefore> {
    let listed = worker_request(
        client,
        &ListPrompts {
            conversation_key: Some(key.to_owned()),
        },
        RPC_TIMEOUT,
    )
    .ok()?;
    Some(
        listed
            .prompts
            .iter()
            .filter_map(|prompt| listed_order(&prompt.prompt).map(|order| (order, &prompt.prompt)))
            .max()
            .map_or(ListedBefore::None, |(_, id)| ListedBefore::Id(id.clone())),
    )
}

/// From the worker's `prompts` listing: how many prompts with the group's words were sent after
/// the read before the group's and before it, and the hashes of prompts sent after it that the
/// agent took or may have.
fn listed_around(
    feed: &dyn WorkerClient,
    key: &str,
    turn: &GroupTurn,
) -> Result<(usize, HashSet<String>)> {
    let Some(ours) = turn.listed.id.as_deref().and_then(listed_order) else {
        return Ok((0, HashSet::new()));
    };
    let listed = worker_request(
        feed,
        &ListPrompts {
            conversation_key: Some(key.to_owned()),
        },
        RPC_TIMEOUT,
    )?;
    let before = match &turn.listed.before {
        Some(ListedBefore::Id(id)) => listed_order(id),
        Some(ListedBefore::None) => Some((0, 0)),
        None => None,
    };
    // A later prompt still waiting may be taken any moment; a copy counts once the agent took it.
    let taken = |prompt: &PromptState| matches!(prompt.delivery, None | Some(PromptDelivery::Read));
    let mut copies = 0;
    let mut later = HashSet::new();
    for prompt in &listed.prompts {
        let Some(order) = listed_order(&prompt.prompt) else {
            continue;
        };
        let waiting = matches!(prompt.delivery, Some(PromptDelivery::Waiting));
        if order > ours && (taken(prompt) || waiting) {
            later.insert(prompt.text_hash.clone());
        } else if order < ours
            && taken(prompt)
            && before.is_some_and(|before| order > before)
            && turn.prompt_hashes.contains(&prompt.text_hash)
        {
            copies += 1;
        }
    }
    Ok((copies, later))
}

/// Each collected message's reply anchor, and whether it is a final reply. A reply too long
/// for one read comes in pieces: they share the anchor of their whole text.
fn reply_anchors_of(collected: &[AgentMessage]) -> Vec<(String, bool)> {
    let record = |msg: &AgentMessage| {
        let rest = msg.id.strip_prefix("vendetta-part:")?;
        rest.rsplit_once(':').map(|(record, _)| record.to_owned())
    };
    let mut anchors = Vec::with_capacity(collected.len());
    let mut at = 0;
    while at < collected.len() {
        let Some(id) = record(&collected[at]) else {
            let msg = &collected[at];
            anchors.push((
                vendetta_protocol::reference::reply_anchor(&msg.text),
                msg.final_reference.is_some(),
            ));
            at += 1;
            continue;
        };
        let pieces = collected[at..]
            .iter()
            .take_while(|msg| record(msg).as_deref() == Some(id.as_str()))
            .count();
        let whole: String = collected[at..at + pieces]
            .iter()
            .map(|msg| msg.text.as_str())
            .collect();
        let is_final = collected[at + pieces - 1].final_reference.is_some();
        let anchor = vendetta_protocol::reference::reply_anchor(&whole);
        anchors.extend(std::iter::repeat_n((anchor, is_final), pieces));
        at += pieces;
    }
    anchors
}

/// What the transcript says of the replies to the group's prompt: the first prompt with one of
/// its hashes after the prompt before it (by the turn's start when that isn't known), up to the
/// next prompt of any kind. `collected` are the anchors about to be posted: one the first read
/// doesn't place reads the most there are.
fn group_replies(
    feed: &dyn WorkerClient,
    key: &str,
    agent_id: &str,
    turn: &GroupTurn,
    collected: &[String],
    heartbeat: &Heartbeat,
) -> GroupReplies {
    // Who sent what, in the order the worker took them: prompts sent after the group's, and
    // ones with its words sent between the read before it and it.
    let (copies_before, mut later_hashes) = match listed_around(feed, key, turn) {
        Ok(around) => around,
        Err(err) => {
            eprintln!("vendetta-telegram-group: prompts error: {err:#}");
            return GroupReplies::Unknown;
        }
    };
    let ours = |entry: &HistoryMessage| turn.prompt_hashes.contains(&shown_hash(entry));
    let mut another_since = false;
    for (round, limit) in HISTORY_READS.into_iter().enumerate() {
        heartbeat.beat();
        let last = round + 1 == HISTORY_READS.len();
        let history = match worker_request(
            feed,
            &ReadAgentHistory {
                id: agent_id.to_owned(),
                limit: Some(limit),
                responses: false,
                reasoning: false,
                hidden: true,
            },
            RPC_TIMEOUT,
        ) {
            Ok(history) => history,
            Err(err) => {
                eprintln!("vendetta-telegram-group: read_agent_history error: {err:#}");
                return GroupReplies::Unknown;
            }
        };
        if !history.supported {
            return GroupReplies::Known {
                only: None,
                earlier: HashSet::new(),
            };
        }
        let entries = &history.messages;
        let whole = entries.len() < limit;
        let first_since = match turn.prompt_before {
            Some(PromptBefore::None) => Some(0),
            Some(PromptBefore::Key(key)) => {
                match entries.iter().position(|entry| entry.key == key) {
                    Some(at) => Some(at + 1),
                    None if !whole && !last => continue,
                    None => None,
                }
            }
            None => None,
        };
        // Without the prompt before it, by the agent's clock; an entry without a time counts.
        let since = |at: usize, entry: &HistoryMessage| match first_since {
            Some(first) => at >= first,
            None => entry.ts_ms <= 0 || entry.ts_ms as u64 >= turn.started_ms,
        };
        // The group's is the one after the copies of its words sent before it.
        let Some(start) = entries
            .iter()
            .enumerate()
            .filter(|(at, entry)| is_prompt(entry) && since(*at, entry) && ours(entry))
            .map(|(at, _)| at)
            .nth(copies_before)
        else {
            another_since = entries
                .iter()
                .enumerate()
                .any(|(at, entry)| is_prompt(entry) && since(at, entry));
            if whole {
                break;
            }
            continue;
        };
        let after = &entries[start + 1..];
        let end = after.iter().position(is_prompt);
        // A prompt sent after the group's that this transcript doesn't show after it: where its
        // replies begin is unknown until it does.
        for entry in after.iter().filter(|entry| is_prompt(entry)) {
            later_hashes.remove(&shown_hash(entry));
        }
        if !later_hashes.is_empty() && end.is_none() {
            if last || whole {
                eprintln!(
                    "vendetta-telegram-group: a prompt sent after the group's is not yet in {agent_id}'s transcript"
                );
                return GroupReplies::Unknown;
            }
            continue;
        }
        let group = reply_anchors(&after[..end.unwrap_or(after.len())]);
        let earlier: HashSet<String> = reply_anchors(&entries[..start])
            .difference(&group)
            .cloned()
            .collect();
        let later = end.map_or_else(HashSet::new, |end| reply_anchors(&after[end..]));
        let placed = |anchor: &String| {
            group.contains(anchor) || earlier.contains(anchor) || later.contains(anchor)
        };
        if !whole && !last && !collected.iter().all(placed) {
            continue;
        }
        return GroupReplies::Known {
            only: end.map(|_| group),
            earlier,
        };
    }
    if another_since {
        // Another prompt came since the group's was sent, and the group's isn't to be found.
        GroupReplies::Known {
            only: Some(HashSet::new()),
            earlier: HashSet::new(),
        }
    } else {
        eprintln!(
            "vendetta-telegram-group: the group's prompt is not yet in {agent_id}'s transcript"
        );
        GroupReplies::Unknown
    }
}

fn enqueue_plain(
    queue: &mut VecDeque<PendingSend>,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    text: &str,
) {
    let chunks = render_plain(text, MAX_UNITS);
    enqueue_chunks(queue, chat_id, thread_id, reply_to_message_id, chunks);
}

fn enqueue_chunks(
    queue: &mut VecDeque<PendingSend>,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    chunks: Vec<Chunk>,
) {
    let now = Instant::now();
    let mut first = true;
    for chunk in chunks {
        if chunk.text.trim().is_empty() {
            continue;
        }
        let rid = if first {
            first = false;
            reply_to_message_id
        } else {
            None
        };
        queue.push_back(PendingSend {
            chat_id,
            thread_id,
            reply_to_message_id: rid,
            payload: OutboundPayload::Chunk(chunk),
            next_attempt_at: now,
        });
    }
}

/// Extracts local images, videos, audio, and files linked in `body` (per the
/// `vendetta` skill's Markdown rules) and enqueues them for Telegram delivery.
/// For sandboxed agents (`is_sandboxed`), host files are never read; if the reply
/// links local media, a short notice is enqueued instead.
fn enqueue_reply_media(
    queue: &mut VecDeque<PendingSend>,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    body: &str,
    agent_cwd: &Path,
    is_sandboxed: bool,
) -> bool {
    use vendetta_media::video::{Linked, MAX_AUDIO, MAX_VIDEOS};
    if is_sandboxed {
        let has_image = vendetta_media::image_references(body).is_ok_and(|refs| {
            refs.iter().any(|t| {
                matches!(
                    vendetta_media::image_reference_path(t),
                    Ok(Some((false, _)))
                )
            })
        });
        let has_media = vendetta_media::video::media_references(body)
            .iter()
            .any(|r| vendetta_media::video::media_reference_path(&r.target).is_some());
        if has_image || has_media {
            enqueue_plain(
                queue,
                chat_id,
                thread_id,
                reply_to_message_id,
                "Linked files stay in the project sandbox and were not attached.",
            );
            return true;
        }
        return false;
    }
    let now = Instant::now();
    let mut enqueued = false;
    let mut unreadable_notes: Vec<String> = Vec::new();

    let resolve = |path: std::path::PathBuf| -> Option<std::path::PathBuf> {
        if path.is_absolute() {
            Some(vendetta_media::video::normalize_path(&path))
        } else if agent_cwd.is_absolute() {
            Some(vendetta_media::video::normalize_path(&agent_cwd.join(path)))
        } else {
            None
        }
    };

    // 1. Images (`![alt](path)` or `[label](image.png)`).
    if let Ok(image_refs) = vendetta_media::image_references(body)
        && image_refs.len() <= 10
    {
        let mut seen_images = HashSet::new();
        let mut photo_images = Vec::new();
        let mut doc_images = Vec::new();
        for target in image_refs {
            let Ok(Some((false, path))) = vendetta_media::image_reference_path(&target) else {
                continue;
            };
            let Some(resolved) = resolve(path) else {
                continue;
            };
            if !seen_images.insert(resolved.clone()) {
                continue;
            }
            let image = match Image::read(&resolved) {
                Ok(img) => img,
                Err(err) => {
                    eprintln!(
                        "vendetta-telegram-group: skip unreadable reply image {}: {err:#}",
                        resolved.display()
                    );
                    let not_found = err.chain().any(|c| {
                        c.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    });
                    unreadable_notes.push(unreadable_attachment_note(&resolved, not_found));
                    continue;
                }
            };
            let converted = match image.webp_photo() {
                Ok(conv) => conv,
                Err(err) => {
                    eprintln!(
                        "vendetta-telegram-group: skip invalid webp reply image {}: {err:#}",
                        resolved.display()
                    );
                    continue;
                }
            };
            let final_img = converted.unwrap_or(image);
            if final_img.photo_compatible() {
                photo_images.push(final_img);
            } else {
                doc_images.push(final_img);
            }
        }
        if photo_images.len() == 1 {
            queue.push_back(PendingSend {
                chat_id,
                thread_id,
                reply_to_message_id,
                payload: OutboundPayload::Photo(photo_images.pop().unwrap()),
                next_attempt_at: now,
            });
            enqueued = true;
        } else if photo_images.len() >= 2 {
            queue.push_back(PendingSend {
                chat_id,
                thread_id,
                reply_to_message_id,
                payload: OutboundPayload::MediaGroup(photo_images),
                next_attempt_at: now,
            });
            enqueued = true;
        }
        for img in doc_images {
            let name = format!("image.{}", img.extension());
            let mime = img.mime().to_owned();
            let bytes = img.bytes().to_vec();
            queue.push_back(PendingSend {
                chat_id,
                thread_id,
                reply_to_message_id,
                payload: OutboundPayload::Document {
                    bytes,
                    name,
                    mime,
                    caption: None,
                    disable_content_type_detection: true,
                },
                next_attempt_at: now,
            });
            enqueued = true;
        }
    }

    // 2. Videos, audio, subtitles, and files (`[label](path)`).
    let mut seen_media = HashSet::new();
    let media_refs: Vec<(Linked, std::path::PathBuf, String)> =
        vendetta_media::video::media_references(body)
            .into_iter()
            .filter_map(|reference| {
                let (kind, path) = vendetta_media::video::media_reference_path(&reference.target)?;
                let resolved = resolve(path)?;
                if !seen_media.insert((kind, resolved.clone())) {
                    return None;
                }
                Some((kind, resolved, reference.label))
            })
            .collect();

    let count_kind = |target: Linked| {
        media_refs
            .iter()
            .filter(|(kind, _, _)| *kind == target)
            .count()
    };
    let over_videos = count_kind(Linked::Video) > MAX_VIDEOS;
    let over_audio = count_kind(Linked::Audio) > MAX_AUDIO;
    let over_subtitles = count_kind(Linked::Subtitles) > vendetta_media::subtitles::MAX_LINKS;
    let over_files = count_kind(Linked::File) > vendetta_media::file::MAX_FILES;

    for (kind, path, label) in media_refs {
        if (kind == Linked::Video && over_videos)
            || (kind == Linked::Audio && over_audio)
            || (kind == Linked::Subtitles && over_subtitles)
            || (kind == Linked::File && over_files)
        {
            continue;
        }
        let (bytes, mime) = match read_reply_media_file(kind, &path) {
            Ok(data) => data,
            Err(err) => {
                eprintln!(
                    "vendetta-telegram-group: skip unreadable reply file {}: {err}",
                    path.display()
                );
                let not_found = std::fs::symlink_metadata(&path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
                unreadable_notes.push(unreadable_attachment_note(&path, not_found));
                continue;
            }
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && n.len() <= 255 && !n.chars().any(char::is_control))
            .unwrap_or("attachment")
            .to_owned();
        let caption = Some(label).filter(|l| {
            !l.is_empty()
                && *l != name
                && l.encode_utf16().count() <= 1024
                && !l.chars().any(char::is_control)
        });
        let payload = match kind {
            Linked::Video => OutboundPayload::Video {
                bytes,
                name,
                mime: mime.to_owned(),
                caption,
            },
            Linked::Audio => OutboundPayload::Audio {
                bytes,
                name,
                mime: mime.to_owned(),
                caption,
            },
            Linked::File | Linked::Subtitles => OutboundPayload::Document {
                bytes,
                name,
                mime: mime.to_owned(),
                caption,
                disable_content_type_detection: false,
            },
        };
        queue.push_back(PendingSend {
            chat_id,
            thread_id,
            reply_to_message_id,
            payload,
            next_attempt_at: now,
        });
        enqueued = true;
    }

    if !unreadable_notes.is_empty() {
        enqueue_plain(
            queue,
            chat_id,
            thread_id,
            reply_to_message_id,
            &unreadable_notes.join("\n"),
        );
        enqueued = true;
    }

    enqueued
}

fn unreadable_attachment_note(path: &Path, not_found: bool) -> String {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.chars().any(char::is_control))
        .unwrap_or("file");
    let reason = if not_found {
        "file not found"
    } else {
        "unreadable file"
    };
    format!("Couldn't attach {name}: {reason}")
}

fn read_reply_media_file(
    kind: vendetta_media::video::Linked,
    path: &Path,
) -> std::result::Result<(Vec<u8>, &'static str), vendetta_media::video::Refusal> {
    use std::io::Read;
    use vendetta_media::video::{Linked, Refusal};
    if kind == Linked::File {
        return vendetta_media::file::read(path, MAX_REPLY_FILE_BYTES);
    }
    let (mut file, metadata) =
        vendetta_media::video::open_within(path, MAX_REPLY_FILE_BYTES, Refusal::TooLargeHere)?;
    if metadata.len() == 0 {
        return Err(Refusal::Unsupported);
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    (&mut file)
        .take(MAX_REPLY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Refusal::Unreadable)?;
    if bytes.len() as u64 != metadata.len() {
        return Err(Refusal::Unreadable);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let mime = match ext.as_deref() {
        Some("mov") => "video/quicktime",
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("ogg" | "opus") => "audio/ogg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("aac") => "audio/aac",
        Some("srt" | "vtt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    Ok((bytes, mime))
}

#[cfg(test)]
fn drain_outbound_queue(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
) {
    drain_outbound_queue_at(bot, tracker, queue, heartbeat, Instant::now());
}

fn drain_outbound_queue_with_retry_bounds(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
    retry_min: Duration,
    retry_max: Duration,
) {
    drain_outbound_queue_with_retry_bounds_at(
        bot,
        tracker,
        queue,
        heartbeat,
        retry_min,
        retry_max,
        Instant::now(),
    );
}

fn send_outbound_payload(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    payload: &OutboundPayload,
) -> Result<()> {
    match payload {
        OutboundPayload::Chunk(chunk) => {
            send_chunk(bot, tracker, chat_id, thread_id, reply_to_message_id, chunk).map(|_| ())
        }
        OutboundPayload::Photo(image) => {
            send_photo(bot, tracker, chat_id, thread_id, reply_to_message_id, image).map(|_| ())
        }
        OutboundPayload::MediaGroup(images) => send_media_group(
            bot,
            tracker,
            chat_id,
            thread_id,
            reply_to_message_id,
            images,
        )
        .map(|_| ()),
        OutboundPayload::Video {
            bytes,
            name,
            mime,
            caption,
        } => send_video(
            bot,
            tracker,
            chat_id,
            thread_id,
            reply_to_message_id,
            caption.as_deref(),
            name,
            mime,
            bytes,
        )
        .map(|_| ()),
        OutboundPayload::Audio {
            bytes,
            name,
            mime,
            caption,
        } => send_audio(
            bot,
            tracker,
            chat_id,
            thread_id,
            reply_to_message_id,
            caption.as_deref(),
            name,
            mime,
            bytes,
        )
        .map(|_| ()),
        OutboundPayload::Document {
            bytes,
            name,
            mime,
            caption,
            disable_content_type_detection,
        } => send_document(
            bot,
            tracker,
            chat_id,
            thread_id,
            reply_to_message_id,
            *disable_content_type_detection,
            caption.as_deref(),
            name,
            mime,
            bytes,
        )
        .map(|_| ()),
    }
}

#[cfg(test)]
fn drain_outbound_queue_at(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
    now: Instant,
) {
    drain_outbound_queue_with_retry_bounds_at(
        bot,
        tracker,
        queue,
        heartbeat,
        Duration::from_secs(1),
        Duration::from_secs(60),
        now,
    );
}

fn drain_outbound_queue_with_retry_bounds_at(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    queue: &mut VecDeque<PendingSend>,
    heartbeat: &Heartbeat,
    retry_min: Duration,
    retry_max: Duration,
    now: Instant,
) {
    while let Some(front) = queue.front_mut() {
        heartbeat.beat();
        if front.next_attempt_at > now {
            break;
        }
        let send_result = send_outbound_payload(
            bot,
            tracker,
            front.chat_id,
            front.thread_id,
            front.reply_to_message_id,
            &front.payload,
        );
        match send_result {
            Ok(()) => {
                queue.pop_front();
            }
            Err(err) => {
                if let Some(refused) = err.downcast_ref::<api::Refused>()
                    && let Some(delay) = refused.retry_after
                {
                    let min = retry_min.min(retry_max);
                    let clamped = delay.clamp(min, retry_max);
                    front.next_attempt_at = now + clamped;
                    eprintln!(
                        "vendetta-telegram-group: Telegram rate limited chat {}; retrying chunk in {}s",
                        front.chat_id,
                        clamped.as_secs()
                    );
                    break;
                }
                eprintln!(
                    "vendetta-telegram-group: dropping outbound chunk for chat {}: {err:#}",
                    front.chat_id
                );
                queue.pop_front();
            }
        }
    }
}

fn restore_persisted_turns(
    state: &StateStore,
    finishing_turn_grace: Duration,
) -> (HashMap<String, GroupTurn>, HashMap<String, String>) {
    let mut turns = HashMap::new();
    let mut cursors = HashMap::new();
    let current_ms = now_ms();
    let now = Instant::now();

    for (key, persisted) in &state.data.active_turns {
        if persisted.replied {
            continue;
        }
        let idle_since = if let Some(idle_ms) = persisted.idle_since_ms {
            let elapsed = Duration::from_millis(current_ms.saturating_sub(idle_ms));
            let limit = if persisted.seen_busy {
                finishing_turn_grace
            } else {
                TURN_REPLY_TTL
            };
            if elapsed >= limit {
                continue;
            }
            Some(now.checked_sub(elapsed).unwrap_or(now))
        } else {
            None
        };

        turns.insert(
            key.clone(),
            GroupTurn {
                chat_id: persisted.chat_id,
                thread_id: persisted.thread_id,
                reply_to_message_id: persisted.reply_to_message_id,
                idle_since,
                last_typing_at: None,
                submitted: true,
                seen_busy: persisted.seen_busy,
                replied: false,
                started_ms: persisted.started_ms,
                prompt_hashes: persisted.prompt_hashes.clone(),
                prompt_before: persisted.prompt_before,
                listed: persisted.listed.clone(),
                read_deferred_at: None,
            },
        );
        if let Some(cursor) = state.data.turn_cursors.get(key) {
            cursors.insert(key.clone(), cursor.clone());
        }
    }
    (turns, cursors)
}

fn sync_persisted_turns(
    state: &mut StateStore,
    active_turns: &HashMap<String, GroupTurn>,
    cursors: &HashMap<String, String>,
    _outbound_queue: &VecDeque<PendingSend>,
) -> Result<()> {
    let current_ms = now_ms();
    let now = Instant::now();
    let mut next_turns = BTreeMap::new();
    let mut next_cursors = BTreeMap::new();

    for (key, turn) in active_turns {
        if !turn.submitted || turn.replied || key.is_empty() {
            continue;
        }
        let idle_since_ms = turn.idle_since.map(|since| {
            let elapsed = now
                .saturating_duration_since(since)
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX);
            current_ms.saturating_sub(elapsed)
        });
        next_turns.insert(
            key.clone(),
            PersistedTurn {
                chat_id: turn.chat_id,
                thread_id: turn.thread_id,
                reply_to_message_id: turn.reply_to_message_id,
                seen_busy: turn.seen_busy,
                replied: false,
                started_ms: turn.started_ms,
                idle_since_ms,
                prompt_hashes: turn.prompt_hashes.clone(),
                prompt_before: turn.prompt_before,
                listed: turn.listed.clone(),
            },
        );
        if let Some(cursor) = cursors.get(key) {
            next_cursors.insert(key.clone(), cursor.clone());
        }
    }

    state.data.active_turns = next_turns;
    state.data.turn_cursors = next_cursors;
    state.save_if_changed()
}

fn flush_finishing_turns(
    feed: &dyn WorkerClient,
    outbound_queue: &mut VecDeque<PendingSend>,
    resolved: &ResolvedBindings,
    cursors: &mut HashMap<String, String>,
    active_turns: &mut HashMap<String, GroupTurn>,
    heartbeat: &Heartbeat,
    read_retry: Duration,
) {
    let candidates: Vec<(String, String, std::path::PathBuf, bool, bool)> = resolved
        .per_binding
        .iter()
        .filter_map(|status| {
            let BindingStatus::Exact(TargetAgent::Live(agent)) = status else {
                return None;
            };
            let key = &agent.conversation_key;
            let turn = active_turns.get(key)?;
            let due = match turn.read_deferred_at {
                Some(at) => at.elapsed() >= read_retry,
                None => {
                    turn.submitted
                        && (turn.seen_busy || turn.replied)
                        && !agent_is_busy_or_waiting(agent)
                }
            };
            if due {
                Some((
                    key.clone(),
                    agent.id.clone(),
                    std::path::PathBuf::from(&agent.cwd),
                    agent.sandbox.is_some(),
                    resolved.conflicted_keys.contains(key),
                ))
            } else {
                None
            }
        })
        .collect();

    for (key, agent_id, cwd, is_sandboxed, is_conflicted) in candidates {
        deliver_for_conversation(
            feed,
            outbound_queue,
            &key,
            &agent_id,
            &cwd,
            is_sandboxed,
            false,
            is_conflicted,
            cursors,
            active_turns,
            heartbeat,
        );
    }
}

fn agent_is_busy_or_waiting(agent: &AgentInfo) -> bool {
    agent.state == State::Running || agent.state == State::Approval || agent.question_pending
}

/// Ends each group turn whose agent went busy again after finishing it: that work answers a
/// later prompt. Runs as soon as the agent list changes, before any reply is read.
fn end_turns_busy_again(
    resolved: &ResolvedBindings,
    active_turns: &mut HashMap<String, GroupTurn>,
) {
    let busy: HashSet<&str> = resolved
        .per_binding
        .iter()
        .filter_map(|status| match status {
            BindingStatus::Exact(TargetAgent::Live(agent)) if agent_is_busy_or_waiting(agent) => {
                Some(agent.conversation_key.as_str())
            }
            _ => None,
        })
        .collect();
    active_turns.retain(|key, turn| {
        let again = busy.contains(key.as_str())
            && turn.submitted
            && turn.seen_busy
            && turn.idle_since.is_some();
        if again {
            eprintln!(
                "vendetta-telegram-group: retiring active group turn for {key} (chat {}): agent started a new busy turn during idle grace",
                turn.chat_id
            );
        }
        !again
    });
}

fn refresh_typing(
    bot: &BotClient,
    resolved: &ResolvedBindings,
    active_turns: &mut HashMap<String, GroupTurn>,
    typing_interval: Duration,
    finishing_turn_grace: Duration,
) {
    refresh_typing_at(
        bot,
        resolved,
        active_turns,
        typing_interval,
        finishing_turn_grace,
        Instant::now(),
    );
}

fn refresh_typing_at(
    bot: &BotClient,
    resolved: &ResolvedBindings,
    active_turns: &mut HashMap<String, GroupTurn>,
    typing_interval: Duration,
    finishing_turn_grace: Duration,
    now: Instant,
) {
    let mut live_running: HashSet<String> = HashSet::new();
    let mut live_busy_or_waiting: HashSet<String> = HashSet::new();
    for status in &resolved.per_binding {
        if let BindingStatus::Exact(TargetAgent::Live(agent)) = status {
            if agent.state == State::Running {
                live_running.insert(agent.conversation_key.clone());
            }
            if agent_is_busy_or_waiting(agent) {
                live_busy_or_waiting.insert(agent.conversation_key.clone());
            }
        }
    }

    end_turns_busy_again(resolved, active_turns);
    active_turns.retain(|key, turn| {
        if live_busy_or_waiting.contains(key) {
            if turn.submitted {
                turn.seen_busy = true;
            }
            turn.idle_since = None;
            return true;
        }
        if turn.read_deferred_at.is_some() {
            let keep = now_ms().saturating_sub(turn.started_ms) < TURN_REPLY_TTL.as_millis() as u64;
            if !keep {
                eprintln!(
                    "vendetta-telegram-group: retiring active group turn for {key} (chat {}): its replies could not be told apart",
                    turn.chat_id
                );
            }
            return keep;
        }
        if turn.replied {
            return false;
        }
        if turn.submitted && turn.seen_busy {
            let since = *turn.idle_since.get_or_insert(now);
            let keep = now.saturating_duration_since(since) < finishing_turn_grace;
            if !keep {
                eprintln!(
                    "vendetta-telegram-group: retiring active group turn for {key} (chat {}): idle grace expired without a reply",
                    turn.chat_id
                );
            }
            return keep;
        }
        let since = *turn.idle_since.get_or_insert(now);
        let keep = now.saturating_duration_since(since) < TURN_REPLY_TTL;
        if !keep {
            eprintln!(
                "vendetta-telegram-group: retiring active group turn for {key} (chat {}): reply TTL expired without a reply",
                turn.chat_id
            );
        }
        keep
    });

    for (key, turn) in active_turns.iter_mut() {
        if !live_running.contains(key) {
            continue;
        }
        let due = turn
            .last_typing_at
            .is_none_or(|prev| now.saturating_duration_since(prev) >= typing_interval);
        if due {
            let _ = bot.send_chat_action(turn.chat_id, turn.thread_id, "typing");
            turn.last_typing_at = Some(now);
        }
    }
}

fn service_declaration() -> Vec<ServiceDeclaration> {
    vec![ServiceDeclaration {
        name: PLUGIN.to_owned(),
        methods: vec![MethodDeclaration {
            name: "post".to_owned(),
            callers: vec![CallerKind::Any],
            deadline_ms: Some(30_000),
            max_args: None,
            max_result: None,
            max_calls: None,
            people: None,
            limits: Default::default(),
            remote: Vec::new(),
        }],
        events: Vec::new(),
    }]
}

fn deserialize_chat_id<'de, D>(deserializer: D) -> std::result::Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = <Value as serde::Deserialize>::deserialize(deserializer)?;
    match val {
        Value::Number(n) => n
            .as_i64()
            .ok_or_else(|| serde::de::Error::custom("chat must be an integer chat_id")),
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .map_err(|_| serde::de::Error::custom("chat must be an integer chat_id")),
        _ => Err(serde::de::Error::custom("chat must be an integer chat_id")),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PostArgs {
    #[serde(deserialize_with = "deserialize_chat_id")]
    chat: i64,
    #[serde(default, alias = "thread_id")]
    topic: Option<i64>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

fn build_file_payloads(files: &[String]) -> Result<Vec<OutboundPayload>> {
    use vendetta_media::video::{Linked, MAX_AUDIO, MAX_VIDEOS};

    let mut payloads = Vec::new();
    let mut photo_images = Vec::new();
    let mut doc_images = Vec::new();
    let mut video_count = 0usize;
    let mut audio_count = 0usize;
    let mut file_count = 0usize;
    let mut media_payloads = Vec::new();

    for raw in files {
        let path = Path::new(raw);
        ensure!(
            path.is_absolute(),
            "attached file path must be absolute: {raw}"
        );
        let normalized = vendetta_media::video::normalize_path(path);
        let ext = normalized
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());

        if matches!(
            ext.as_deref(),
            Some("png" | "jpg" | "jpeg" | "webp" | "gif")
        ) {
            ensure!(
                photo_images.len() + doc_images.len() < 10,
                "at most 10 images per post"
            );
            let image = Image::read(&normalized)
                .with_context(|| format!("read image {}", normalized.display()))?;
            let converted = image
                .webp_photo()
                .with_context(|| format!("convert image {}", normalized.display()))?;
            let final_img = converted.unwrap_or(image);
            if final_img.photo_compatible() {
                photo_images.push(final_img);
            } else {
                doc_images.push(final_img);
            }
            continue;
        }

        let kind = match ext.as_deref() {
            Some("mp4" | "mov" | "webm" | "mkv" | "avi") => {
                video_count += 1;
                ensure!(
                    video_count <= MAX_VIDEOS,
                    "at most {MAX_VIDEOS} videos per post"
                );
                Linked::Video
            }
            Some("mp3" | "wav" | "ogg" | "opus" | "m4a" | "flac" | "aac") => {
                audio_count += 1;
                ensure!(
                    audio_count <= MAX_AUDIO,
                    "at most {MAX_AUDIO} audio files per post"
                );
                Linked::Audio
            }
            _ => {
                file_count += 1;
                ensure!(
                    file_count <= vendetta_media::file::MAX_FILES,
                    "at most {} files per post",
                    vendetta_media::file::MAX_FILES
                );
                Linked::File
            }
        };

        let (bytes, mime) = read_reply_media_file(kind, &normalized)
            .map_err(|err| anyhow::anyhow!("read file {}: {err}", normalized.display()))?;
        let name = normalized
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && n.len() <= 255 && !n.chars().any(char::is_control))
            .unwrap_or("attachment")
            .to_owned();
        let payload = match kind {
            Linked::Video => OutboundPayload::Video {
                bytes,
                name,
                mime: mime.to_owned(),
                caption: None,
            },
            Linked::Audio => OutboundPayload::Audio {
                bytes,
                name,
                mime: mime.to_owned(),
                caption: None,
            },
            Linked::File | Linked::Subtitles => OutboundPayload::Document {
                bytes,
                name,
                mime: mime.to_owned(),
                caption: None,
                disable_content_type_detection: false,
            },
        };
        media_payloads.push(payload);
    }

    if photo_images.len() == 1 {
        payloads.push(OutboundPayload::Photo(photo_images.pop().unwrap()));
    } else if photo_images.len() >= 2 {
        payloads.push(OutboundPayload::MediaGroup(photo_images));
    }
    for img in doc_images {
        payloads.push(OutboundPayload::Document {
            name: format!("image.{}", img.extension()),
            mime: img.mime().to_owned(),
            bytes: img.bytes().to_vec(),
            caption: None,
            disable_content_type_detection: true,
        });
    }
    payloads.extend(media_payloads);
    Ok(payloads)
}

fn build_post_payloads(args: &PostArgs) -> Result<Vec<OutboundPayload>> {
    if let Some(topic) = args.topic {
        ensure!(topic > 0, "topic must be a positive integer");
    }
    let text = args.text.as_deref().unwrap_or("");
    let has_text = !text.trim().is_empty();
    ensure!(
        has_text || !args.files.is_empty(),
        "post requires non-empty text or at least one file"
    );

    let mut payloads = Vec::new();
    if has_text {
        let chunks = render_markdown_default(text);
        for chunk in chunks {
            if !chunk.text.trim().is_empty() {
                payloads.push(OutboundPayload::Chunk(chunk));
            }
        }
    }
    if !args.files.is_empty() {
        payloads.extend(build_file_payloads(&args.files)?);
    }
    ensure!(
        !payloads.is_empty(),
        "post produced no sendable text or files"
    );
    Ok(payloads)
}

#[allow(clippy::too_many_arguments)]
fn execute_post_service(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    settings: &Settings,
    resolved: &ResolvedBindings,
    taken: &ServiceCall,
    heartbeat: &Heartbeat,
) -> Result<Value> {
    ensure!(
        taken.method == "post",
        "unknown service method {:?}",
        taken.method
    );
    ensure!(
        taken.caller.on_behalf.is_none(),
        "post service is only available to the owner's local worker"
    );
    let args: PostArgs =
        serde_json::from_value(taken.args.clone()).context("invalid arguments for post")?;
    let Some((_, status)) = find_binding_with_status(settings, resolved, args.chat) else {
        anyhow::bail!("chat {} is not a bound Telegram group", args.chat);
    };
    match status {
        BindingStatus::Conflicted(why) => {
            anyhow::bail!("group binding for chat {} is conflicted: {why}", args.chat);
        }
        BindingStatus::Invalid(err) => {
            anyhow::bail!("group binding for chat {} is invalid: {err}", args.chat);
        }
        _ => {}
    }

    let payloads = build_post_payloads(&args)?;
    let total = payloads.len();
    for payload in &payloads {
        heartbeat.beat();
        send_outbound_payload(bot, tracker, args.chat, args.topic, None, payload)
            .with_context(|| format!("send post to chat {}", args.chat))?;
    }
    Ok(json!({
        "ok": true,
        "chat": args.chat,
        "topic": args.topic,
        "sent": total,
    }))
}

#[allow(clippy::too_many_arguments)]
fn handle_service_call(
    feed: &dyn WorkerClient,
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    settings: &Settings,
    resolved: &ResolvedBindings,
    call: u64,
    heartbeat: &Heartbeat,
) {
    let Ok(taken) = feed
        .call_timeout("service_take", json!({ "call": call }), RPC_TIMEOUT)
        .and_then(|taken| Ok(serde_json::from_value::<ServiceCall>(taken)?))
    else {
        return;
    };
    let reply = match execute_post_service(bot, tracker, settings, resolved, &taken, heartbeat) {
        Ok(result) => json!({ "call": call, "result": result }),
        Err(err) => {
            eprintln!(
                "vendetta-telegram-group: service {} failed: {err:#}",
                taken.method
            );
            json!({ "call": call, "error": format!("{err:#}") })
        }
    };
    if let Err(err) = feed.call_timeout("service_reply", reply, RPC_TIMEOUT) {
        eprintln!(
            "vendetta-telegram-group: service_reply for {} failed: {err:#}",
            taken.method
        );
    }
}

fn format_status_message(status: &BindingStatus, chat_id: i64) -> String {
    match status {
        BindingStatus::Exact(target) => {
            let title = if target.title().trim().is_empty() {
                target.conversation_key()
            } else {
                target.title()
            };
            let project = target.project_label();
            if project.is_empty() {
                format!("{title}: {}", target.state_summary())
            } else {
                format!("{title} ({project}): {}", target.state_summary())
            }
        }
        BindingStatus::None => "No matching agent found for this group binding.".to_owned(),
        BindingStatus::Ambiguous(n) => {
            format!("Binding is ambiguous ({n} matching agents); narrow the title or id.")
        }
        BindingStatus::Conflicted(why) => {
            eprintln!(
                "vendetta-telegram-group: conflicting group binding for chat {chat_id}: {why}"
            );
            "Group binding conflicts with another binding; fix the groups in config.toml."
                .to_owned()
        }
        BindingStatus::Invalid(err) => {
            eprintln!("vendetta-telegram-group: invalid group binding for chat {chat_id}: {err}");
            "Invalid group binding; fix the groups in config.toml.".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::{
        io::{BufReader, Read as _, Write as _},
        net::TcpListener,
        os::unix::net::UnixListener,
    };
    use vendetta_protocol::{Frame, ProviderId, Welcome, read_frame, write_frame};

    #[derive(Default)]
    struct MockBotState {
        updates: Vec<Value>,
        sent_messages: Vec<Value>,
        sent_photos: Vec<String>,
        sent_documents: Vec<String>,
        reactions: Vec<Value>,
        chat_actions: Vec<Value>,
        send_scripted_errors: VecDeque<(u16, Value)>,
        fail_get_updates_remaining: usize,
    }

    fn start_mock_bot_api(state: Arc<Mutex<MockBotState>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let state = state.clone();
                thread::spawn(move || {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    loop {
                        let Ok(n) = stream.read(&mut tmp) else { return };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&buf[..hdr_end]);
                            let content_len = headers
                                .lines()
                                .find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    k.eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            if buf.len() >= hdr_end + 4 + content_len {
                                let path = headers
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .split_whitespace()
                                    .nth(1)
                                    .unwrap_or("")
                                    .to_owned();
                                let method = path.rsplit('/').next().unwrap_or("");
                                let raw_body = &buf[hdr_end + 4..hdr_end + 4 + content_len];
                                let payload: Value =
                                    serde_json::from_slice(raw_body).unwrap_or(Value::Null);
                                let (status, body_val) = {
                                    let mut guard = state.lock();
                                    match method {
                                        "getMe" => (
                                            200u16,
                                            json!({"ok": true, "result": {"id": 999, "is_bot": true, "username": "grp_bot"}}),
                                        ),
                                        "getUpdates" => {
                                            if guard.fail_get_updates_remaining > 0 {
                                                guard.fail_get_updates_remaining -= 1;
                                                (
                                                    500u16,
                                                    json!({"ok": false, "error_code": 500, "description": "Internal error"}),
                                                )
                                            } else {
                                                let offset =
                                                    payload["offset"].as_i64().unwrap_or(0);
                                                let has_updates = |g: &MockBotState| {
                                                    g.updates.iter().any(|u| {
                                                        u["update_id"].as_i64().unwrap_or(0)
                                                            >= offset
                                                    })
                                                };
                                                if !has_updates(&guard) {
                                                    // Throttle empty long-polls without a busy TCP loop.
                                                    let idle_wait = parking_lot::Condvar::new();
                                                    let _ = idle_wait.wait_for(
                                                        &mut guard,
                                                        Duration::from_millis(25),
                                                    );
                                                }
                                                let batch: Vec<Value> = guard
                                                    .updates
                                                    .iter()
                                                    .filter(|u| {
                                                        u["update_id"].as_i64().unwrap_or(0)
                                                            >= offset
                                                    })
                                                    .cloned()
                                                    .collect();
                                                (200u16, json!({"ok": true, "result": batch}))
                                            }
                                        }
                                        "sendMessage" => {
                                            if let Some((err_status, err_body)) =
                                                guard.send_scripted_errors.pop_front()
                                            {
                                                (err_status, err_body)
                                            } else {
                                                let id = 800 + guard.sent_messages.len() as i64;
                                                guard.sent_messages.push(payload.clone());
                                                (
                                                    200u16,
                                                    json!({"ok": true, "result": {"message_id": id, "chat": {"id": payload["chat_id"]}}}),
                                                )
                                            }
                                        }
                                        "sendPhoto" => {
                                            let id = 900 + guard.sent_photos.len() as i64;
                                            guard.sent_photos.push(
                                                String::from_utf8_lossy(raw_body).into_owned(),
                                            );
                                            (
                                                200u16,
                                                json!({"ok": true, "result": {"message_id": id, "chat": {"id": 0}}}),
                                            )
                                        }
                                        "sendDocument" => {
                                            let id = 950 + guard.sent_documents.len() as i64;
                                            guard.sent_documents.push(
                                                String::from_utf8_lossy(raw_body).into_owned(),
                                            );
                                            (
                                                200u16,
                                                json!({"ok": true, "result": {"message_id": id, "chat": {"id": 0}}}),
                                            )
                                        }
                                        "setMessageReaction" => {
                                            guard.reactions.push(payload);
                                            (200u16, json!({"ok": true, "result": true}))
                                        }
                                        "sendChatAction" => {
                                            guard.chat_actions.push(payload);
                                            (200u16, json!({"ok": true, "result": true}))
                                        }
                                        _ => (200u16, json!({"ok": true, "result": true})),
                                    }
                                };
                                let body = body_val.to_string();
                                let resp = format!(
                                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                );
                                let _ = stream.write_all(resp.as_bytes());
                                return;
                            }
                        }
                    }
                });
            }
        });
        format!("http://{addr}")
    }

    #[derive(Default)]
    struct MockControlState {
        agents: Vec<Value>,
        scripted_agent_polls: VecDeque<Vec<Value>>,
        history: Vec<Value>,
        resume_into_agent: Option<Value>,
        resume_calls: usize,
        append_reply_on_prompt: Option<Value>,
        /// Agents listed once a read returns messages: the agent turned busy as it replied.
        agents_after_reply_read: Option<Vec<Value>>,
        /// A message the transcript gains once a read returns messages.
        append_after_reply_read: Option<Value>,
        /// Prompts and final replies `read_agent_history` shows, the plugin's prompts among
        /// them; none: the harness keeps no history.
        transcript: Option<Vec<Value>>,
        /// Held by the next `read_agent_messages` once it has its answer: it says it holds,
        /// then waits for a release.
        hold_next_read: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
        /// The transcript shows the plugin's prompts as a sandbox's agent gets them.
        escape_prompts: bool,
        /// `read_agent_history` calls that fail before one answers.
        history_errors: usize,
        /// The `limit` of each `read_agent_history` call.
        history_limits: Vec<Value>,
        /// When each `read_agent_history` call came.
        history_reads_at: Vec<Instant>,
        /// How far behind the host's clock the transcript times the plugin's prompts.
        transcript_clock_lag_ms: u64,
        /// The worker's `prompts` listing, the plugin's prompts among them.
        listing: Vec<Value>,
        /// Just before the plugin's prompt: the owner sends the same words and gets this reply.
        owner_copy_before_prompt: Option<String>,
        /// After the first read before the plugin's prompt: the owner sends these words and
        /// gets this reply.
        owner_copy_after_first_read: Option<(String, String)>,
        /// Just before the plugin's prompt: the owner sends these words, and the agent takes
        /// them.
        prompt_before_ours: Option<String>,
        messages: Vec<Value>,
        cursor: usize,
        prompts: Vec<Value>,
        fail_prompt_uncertain: bool,
        reject_prompt_reason: Option<String>,
        /// `reject_prompt_reason` refuses every prompt, not only the first.
        reject_every_prompt: bool,
        list_agents_calls: usize,
        feed_writer: Option<Arc<Mutex<std::os::unix::net::UnixStream>>>,
        registered_services: Option<Value>,
        pending_service_calls: HashMap<u64, Value>,
        service_replies: Vec<Value>,
        /// Each `alert` the plugin set: what it told the owner.
        alerts: Vec<Value>,
    }

    fn start_mock_control(sock_path: &std::path::Path, state: Arc<Mutex<MockControlState>>) {
        let listener = UnixListener::bind(sock_path).unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let state = state.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let writer = Arc::new(Mutex::new(stream));
                    while let Ok(Some(frame)) = read_frame(&mut reader) {
                        let Frame::Request { id, method, params } = frame else {
                            continue;
                        };
                        let reply = match method.as_str() {
                            "hello" => Ok(serde_json::to_value(Welcome {
                                protocol: vendetta_protocol::PROTOCOL,
                                tmux_socket: "/tmp/tmux".into(),
                                build: Default::default(),
                            })
                            .unwrap()),
                            "subscribe" => {
                                state.lock().feed_writer = Some(writer.clone());
                                Ok(json!({}))
                            }
                            "report_health" => Ok(json!({})),
                            "set_services" => {
                                state.lock().registered_services = Some(params);
                                Ok(json!({}))
                            }
                            "service_take" => {
                                let call_id = params["call"].as_u64().unwrap_or_default();
                                let found = state.lock().pending_service_calls.remove(&call_id);
                                match found {
                                    Some(call) => Ok(call),
                                    None => Err(anyhow::anyhow!("unknown service call {call_id}")),
                                }
                            }
                            "service_reply" => {
                                state.lock().service_replies.push(params);
                                Ok(json!({}))
                            }
                            "list_agents" => {
                                let mut guard = state.lock();
                                guard.list_agents_calls += 1;
                                if guard.resume_calls > 0
                                    && let Some(next) = guard.scripted_agent_polls.pop_front()
                                {
                                    guard.agents = next;
                                }
                                Ok(json!({"agents": guard.agents.clone()}))
                            }
                            "list_history" => Ok(json!({"entries": state.lock().history.clone()})),
                            "resume_agent" => {
                                let mut guard = state.lock();
                                guard.resume_calls += 1;
                                if let Some(agent) = guard.resume_into_agent.take() {
                                    guard.agents.push(agent);
                                }
                                Ok(json!({}))
                            }
                            "alert" => {
                                state.lock().alerts.push(params.clone());
                                Ok(json!({"id": 1}))
                            }
                            "read_agent" => {
                                let guard = state.lock();
                                let id = params["id"].as_str().unwrap_or("");
                                let agent =
                                    guard.agents.iter().find(|a| a["id"].as_str() == Some(id));
                                let (input_ready, blocked_reason) = match agent {
                                    Some(a) if a["question_pending"] == true => {
                                        (false, json!("question_pending"))
                                    }
                                    Some(a) => match a["state"].as_str() {
                                        Some("idle" | "input") => (true, Value::Null),
                                        Some("running") => (false, json!("working")),
                                        Some("approval") => (false, json!("approval")),
                                        _ => (false, json!("unknown_state")),
                                    },
                                    None => (false, json!("unavailable")),
                                };
                                Ok(json!({
                                    "id": id,
                                    "text": "",
                                    "truncated": false,
                                    "untrusted": true,
                                    "input_ready": input_ready,
                                    "input_blocked_reason": blocked_reason
                                }))
                            }
                            "read_agent_messages" => {
                                let mut guard = state.lock();
                                if params["cursor"].is_null() {
                                    // Baseline: skip existing historical messages!
                                    guard.cursor = guard.messages.len();
                                    Ok(json!({
                                        "id": params["id"],
                                        "cursor": guard.cursor.to_string(),
                                        "messages": [],
                                        "supported": true,
                                        "has_more": false,
                                        "reset": false,
                                        "untrusted": true,
                                        "local_root": null
                                    }))
                                } else {
                                    let start: usize = params["cursor"]
                                        .as_str()
                                        .and_then(|s| s.parse().ok())
                                        .unwrap_or(0);
                                    let msgs = if start < guard.messages.len() {
                                        guard.messages[start..].to_vec()
                                    } else {
                                        Vec::new()
                                    };
                                    guard.cursor = guard.messages.len();
                                    if !msgs.is_empty() {
                                        if let Some(agents) = guard.agents_after_reply_read.take() {
                                            guard.agents = agents;
                                        }
                                        if let Some(msg) = guard.append_after_reply_read.take() {
                                            guard.messages.push(msg);
                                        }
                                    }
                                    let answer = json!({
                                        "id": params["id"],
                                        "cursor": guard.cursor.to_string(),
                                        "messages": msgs,
                                        "supported": true,
                                        "has_more": false,
                                        "reset": false,
                                        "untrusted": true,
                                        "local_root": null
                                    });
                                    let hold = guard.hold_next_read.take();
                                    drop(guard);
                                    if let Some((held, release)) = hold {
                                        let _ = held.send(());
                                        let _ = release.recv();
                                    }
                                    Ok(answer)
                                }
                            }
                            "read_agent_history" => {
                                let mut guard = state.lock();
                                guard.history_limits.push(params["limit"].clone());
                                guard.history_reads_at.push(Instant::now());
                                if guard.history_errors > 0 {
                                    guard.history_errors -= 1;
                                    Err(anyhow::anyhow!(
                                        "Exact transcript is temporarily unavailable"
                                    ))
                                } else {
                                    // Entries for input with no prompt to show come only when
                                    // asked for.
                                    let asked = params["hidden"] == true;
                                    let answer = match &guard.transcript {
                                        Some(entries) => {
                                            let shown: Vec<&Value> = entries
                                                .iter()
                                                .filter(|entry| asked || entry["hidden"] != true)
                                                .collect();
                                            json!({"supported": true, "messages": shown})
                                        }
                                        None => json!({"supported": false, "messages": []}),
                                    };
                                    if let Some((words, reply)) =
                                        guard.owner_copy_after_first_read.take()
                                    {
                                        owner_sends(&mut guard, &words, Some(&reply));
                                    }
                                    Ok(answer)
                                }
                            }
                            "prompts" => {
                                let mut guard = state.lock();
                                let answer = json!({"prompts": guard.listing.clone()});
                                if let Some((words, reply)) =
                                    guard.owner_copy_after_first_read.take()
                                {
                                    owner_sends(&mut guard, &words, Some(&reply));
                                }
                                Ok(answer)
                            }
                            "plugin_prompt" => {
                                let mut guard = state.lock();
                                guard.prompts.push(params.clone());
                                let key = guard.prompts.len() as u64;
                                let sent = params["text"].as_str().unwrap_or_default();
                                if let Some(reply) = guard.owner_copy_before_prompt.take() {
                                    owner_sends(&mut guard, sent, Some(&reply));
                                }
                                if let Some(words) = guard.prompt_before_ours.take() {
                                    owner_sends(&mut guard, &words, None);
                                }
                                let ours = listed(&guard.listing, sent, "plugin");
                                let prompt_id = ours["prompt"].clone();
                                guard.listing.push(ours);
                                let text = sent;
                                let text = if guard.escape_prompts {
                                    vendetta_protocol::sharing::escape_sender_lines(text)
                                } else {
                                    text.to_owned()
                                };
                                let ts_ms =
                                    vendetta_protocol::now_ms() - guard.transcript_clock_lag_ms;
                                if let Some(entries) = guard.transcript.as_mut() {
                                    entries.push(json!({
                                        "owner": true,
                                        "text": text,
                                        "ts_ms": ts_ms,
                                        "key": key
                                    }));
                                }
                                if guard.fail_prompt_uncertain {
                                    // Drop connection immediately to simulate uncertain delivery!
                                    drop(guard);
                                    let _ = writer.lock().shutdown(std::net::Shutdown::Both);
                                    return;
                                }
                                let refusal = if guard.reject_every_prompt {
                                    guard.reject_prompt_reason.clone()
                                } else {
                                    guard.reject_prompt_reason.take()
                                };
                                if let Some(reason) = refusal {
                                    Ok(json!({
                                        "id": params["id"],
                                        "submitted": false,
                                        "reason": reason
                                    }))
                                } else {
                                    if let Some(msg) = guard.append_reply_on_prompt.take() {
                                        if let Some(entries) = guard.transcript.as_mut() {
                                            entries.push(history_reply(
                                                msg["text"].as_str().unwrap_or_default(),
                                            ));
                                        }
                                        guard.messages.push(msg);
                                    }
                                    Ok(
                                        json!({"id": params["id"], "submitted": true, "prompt": prompt_id}),
                                    )
                                }
                            }
                            _ => Ok(json!({})),
                        };
                        let mut writer_guard = writer.lock();
                        if write_frame(&mut *writer_guard, &Frame::response(id, reply, "too_large"))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            }
        });
    }

    fn sample_agent(state: &str, question_pending: bool) -> Value {
        json!({
            "id": "ag-1",
            "provider": ProviderId::new("codex").unwrap(),
            "session_id": "s1",
            "title": "backend-api",
            "state": state,
            "pid": 123,
            "process_key": "proc-1",
            "project": "vendetta",
            "project_id": "p1",
            "project_name": "Vendetta",
            "cwd": "/tmp",
            "conversation_key": "conv-1",
            "question_pending": question_pending
        })
    }

    #[test]
    fn loopback_end_to_end_baselines_history_prompts_agent_and_delivers_reply() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("ctrl.sock");
        let ctrl_state = Arc::new(Mutex::new(MockControlState {
            agents: vec![sample_agent("input", false)],
            // Historical message present BEFORE startup must NEVER be replayed.
            messages: vec![
                json!({"id": "old-1", "text": "historical secret", "schedule_run": null}),
            ],
            ..Default::default()
        }));
        start_mock_control(&sock, ctrl_state.clone());

        let bot_state = Arc::new(Mutex::new(MockBotState::default()));
        let api_base = start_mock_bot_api(bot_state.clone());
        let token = format!("999:{}", "x".repeat(35));
        let stop = Arc::new(AtomicBool::new(false));
        let bot = BotClient::for_test(&token, &api_base, stop.clone()).unwrap();
        let identity = bot.get_me().unwrap();

        let settings: Settings = serde_json::from_value(json!({
            "token": {"env": "UNUSED"},
            "allowed_user_ids": [42],
            "groups": [{
                "chat_id": -1001,
                "project": "vendetta",
                "title": "^backend-api$",
                "label": "tg-group"
            }]
        }))
        .unwrap();
        let store = StateStore::open_in(tmp.path().join("state")).unwrap();
        let feed = Client::connect(&sock, PLUGIN).unwrap();
        let actions = Client::connect(&sock, PLUGIN).unwrap();

        let stop_loop = stop.clone();
        let handle = thread::spawn(move || {
            run_loop(
                settings,
                store,
                bot,
                identity,
                feed,
                actions,
                stop_loop,
                PollConfig {
                    poll_timeout_secs: 0,
                    event_wait: Duration::from_millis(20),
                    typing_interval: Duration::from_secs(60),
                    ..Default::default()
                },
            )
        });

        // Wait for startup, then confirm no historical message replayed.
        let baseline_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < baseline_deadline && ctrl_state.lock().registered_services.is_none()
        {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ctrl_state.lock().registered_services.is_some());
        assert!(bot_state.lock().sent_messages.is_empty());

        // Inject /status and a @grp_bot prompt update.
        {
            let mut b = bot_state.lock();
            b.updates.push(json!({
                "update_id": 1,
                "message": {
                    "message_id": 10,
                    "from": {"id": 42, "is_bot": false, "username": "alice"},
                    "chat": {"id": -1001, "type": "supergroup"},
                    "date": 1700000000,
                    "text": "/status@grp_bot",
                    "entities": [{"type": "bot_command", "offset": 0, "length": 15}]
                }
            }));
            b.updates.push(json!({
                "update_id": 2,
                "message": {
                    "message_id": 11,
                    "from": {"id": 42, "is_bot": false, "username": "alice"},
                    "chat": {"id": -1001, "type": "supergroup"},
                    "date": 1700000001,
                    "text": "@grp_bot run checks",
                    "entities": [{"type": "mention", "offset": 0, "length": 8}]
                }
            }));
        }

        // Wait for plugin_prompt to be received by mock control.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && ctrl_state.lock().prompts.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }
        let prompts = ctrl_state.lock().prompts.clone();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0]["text"], "[Telegram @alice]: run checks");
        assert_eq!(prompts[0]["label"], "tg-group");
        assert_eq!(prompts[0]["require_idle"], true);

        // Push a new completed agent message and Transcript event.
        {
            let mut c = ctrl_state.lock();
            c.messages
                .push(json!({"id": "m2", "text": "**All tests passed**", "schedule_run": null}));
            if let Some(writer) = c.feed_writer.clone() {
                drop(c);
                let mut guard = writer.lock();
                let _ = write_frame(
                    &mut *guard,
                    &Frame::Event {
                        seq: 1,
                        event: Event::Transcript {
                            process_key: "proc-1".into(),
                        },
                    },
                );
            }
        }

        // Push Agents transition to question_pending = true: the owner hears of it, the group not.
        let lists_before = ctrl_state.lock().list_agents_calls;
        {
            let mut c = ctrl_state.lock();
            c.agents = vec![sample_agent("input", true)];
            if let Some(writer) = c.feed_writer.clone() {
                drop(c);
                let mut guard = writer.lock();
                let _ = write_frame(
                    &mut *guard,
                    &Frame::Event {
                        seq: 2,
                        event: Event::Agents,
                    },
                );
            }
        }

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && ctrl_state.lock().list_agents_calls == lists_before {
            thread::sleep(Duration::from_millis(20));
        }

        stop.store(true, Ordering::Release);
        handle.join().unwrap().unwrap();

        let sent = bot_state.lock().sent_messages.clone();
        assert!(sent.iter().any(|m| {
            m["text"]
                .as_str()
                .is_some_and(|t| t.contains("backend-api") && t.contains("ready"))
        }));
        let reply = sent
            .iter()
            .find(|m| m["text"] == "All tests passed")
            .expect("missing agent reply");
        assert_eq!(reply["reply_to_message_id"], 11);
        assert!(reply.get("entities").is_some());
        assert!(!sent.iter().any(|m| {
            m["text"]
                .as_str()
                .is_some_and(|t| t.contains("waiting for owner"))
        }));
        assert!(
            bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| { r["message_id"] == 11 && r["reaction"][0]["emoji"] == "👍" })
        );
    }

    #[test]
    fn uncertain_plugin_prompt_is_never_retried() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("ctrl.sock");
        let ctrl_state = Arc::new(Mutex::new(MockControlState {
            agents: vec![sample_agent("input", false)],
            fail_prompt_uncertain: true,
            ..Default::default()
        }));
        start_mock_control(&sock, ctrl_state.clone());

        let bot_state = Arc::new(Mutex::new(MockBotState {
            updates: vec![json!({
                "update_id": 1,
                "message": {
                    "message_id": 20,
                    "from": {"id": 42, "is_bot": false, "username": "alice"},
                    "chat": {"id": -1001, "type": "supergroup"},
                    "date": 1700000000,
                    "text": "@grp_bot deploy",
                    "entities": [{"type": "mention", "offset": 0, "length": 8}]
                }
            })],
            ..Default::default()
        }));
        let api_base = start_mock_bot_api(bot_state.clone());
        let token = format!("999:{}", "x".repeat(35));
        let stop = Arc::new(AtomicBool::new(false));
        let bot = BotClient::for_test(&token, &api_base, stop.clone()).unwrap();
        let identity = bot.get_me().unwrap();

        let settings: Settings = serde_json::from_value(json!({
            "token": {"env": "UNUSED"},
            "allowed_user_ids": [42],
            "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
        }))
        .unwrap();
        let store = StateStore::open_in(tmp.path().join("state")).unwrap();
        let feed = Client::connect(&sock, PLUGIN).unwrap();
        let actions = Client::connect(&sock, PLUGIN).unwrap();

        let stop_loop = stop.clone();
        let handle = thread::spawn(move || {
            run_loop(
                settings,
                store,
                bot,
                identity,
                feed,
                actions,
                stop_loop,
                PollConfig {
                    poll_timeout_secs: 0,
                    event_wait: Duration::from_millis(20),
                    typing_interval: Duration::from_secs(60),
                    ..Default::default()
                },
            )
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && ctrl_state.lock().alerts.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }

        stop.store(true, Ordering::Release);
        handle.join().unwrap().unwrap();

        // Exactly 1 plugin_prompt attempt, never retried; the owner hears of it, the group not.
        assert_eq!(ctrl_state.lock().prompts.len(), 1);
        let alerts = ctrl_state.lock().alerts.clone();
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["agent"], "conv-1");
        assert!(
            alerts[0]["text"]
                .as_str()
                .is_some_and(|t| t.contains("may not have reached") && t.contains("not sent again"))
        );
        assert!(bot_state.lock().sent_messages.is_empty());
        assert!(
            bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 20 && r["reaction"][0]["emoji"] == "🤷")
        );
    }

    struct TestHarness {
        _tmp: tempfile::TempDir,
        ctrl_state: Arc<Mutex<MockControlState>>,
        bot_state: Arc<Mutex<MockBotState>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<Result<()>>>,
    }

    impl TestHarness {
        fn start(ctrl_init: MockControlState, bot_init: MockBotState, settings_val: Value) -> Self {
            Self::start_with_config(
                ctrl_init,
                bot_init,
                settings_val,
                PollConfig {
                    poll_timeout_secs: 0,
                    event_wait: Duration::from_millis(20),
                    typing_interval: Duration::from_secs(60),
                    finishing_turn_grace: FINISHING_TURN_GRACE,
                    read_retry: Duration::from_millis(20),
                    ..Default::default()
                },
            )
        }

        fn start_with_config(
            ctrl_init: MockControlState,
            bot_init: MockBotState,
            settings_val: Value,
            config: PollConfig,
        ) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let sock = tmp.path().join("ctrl.sock");
            let ctrl_state = Arc::new(Mutex::new(ctrl_init));
            start_mock_control(&sock, ctrl_state.clone());

            let bot_state = Arc::new(Mutex::new(bot_init));
            let api_base = start_mock_bot_api(bot_state.clone());
            let token = format!("999:{}", "x".repeat(35));
            let stop = Arc::new(AtomicBool::new(false));
            let bot = BotClient::for_test(&token, &api_base, stop.clone()).unwrap();
            let identity = bot.get_me().unwrap();

            let settings: Settings = serde_json::from_value(settings_val).unwrap();
            let store = StateStore::open_in(tmp.path().join("state")).unwrap();
            let feed = Client::connect(&sock, PLUGIN).unwrap();
            let actions = Client::connect(&sock, PLUGIN).unwrap();

            let stop_loop = stop.clone();
            let handle = thread::spawn(move || {
                run_loop(
                    settings, store, bot, identity, feed, actions, stop_loop, config,
                )
            });

            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && ctrl_state.lock().registered_services.is_none() {
                thread::sleep(Duration::from_millis(10));
            }
            assert!(ctrl_state.lock().registered_services.is_some());

            Self {
                _tmp: tmp,
                ctrl_state,
                bot_state,
                stop,
                handle: Some(handle),
            }
        }

        /// The loop's saved state; null before its first save.
        fn persisted_state(&self) -> Value {
            std::fs::read(self._tmp.path().join("state/state.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or(Value::Null)
        }

        /// Group turns in the loop's saved state: a turn leaves it when the loop retires it.
        fn persisted_turns(&self) -> usize {
            let state = self.persisted_state();
            if state.is_null() {
                return usize::MAX;
            }
            state["active_turns"]
                .as_object()
                .map_or(0, |turns| turns.len())
        }

        fn emit_event(&self, seq: u64, event: Event) {
            let writer = self.ctrl_state.lock().feed_writer.clone();
            if let Some(writer) = writer {
                let mut guard = writer.lock();
                let _ = write_frame(&mut *guard, &Frame::Event { seq, event });
            }
        }

        fn finish(mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap().unwrap();
            }
        }
    }

    #[test]
    fn owner_prompted_turn_does_not_leak_to_group_while_group_turn_posts() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState::default(),
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        // Owner prompts the agent directly: Transcript grows without any active group turn.
        {
            let mut c = harness.ctrl_state.lock();
            c.messages.push(json!({
                "id": "m-owner",
                "text": "owner-only secret reply",
                "schedule_run": null
            }));
        }
        harness.emit_event(
            1,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );

        // Wait for cursor to advance past m-owner (cursor == 2).
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor < 2 {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(harness.ctrl_state.lock().cursor, 2);
        assert!(harness.bot_state.lock().sent_messages.is_empty());

        // Now a group user sends a prompt and receives a group reply.
        harness.bot_state.lock().updates.push(json!({
            "update_id": 1,
            "message": {
                "message_id": 15,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000001,
                "text": "@grp_bot summarize",
                "entities": [{"type": "mention", "offset": 0, "length": 8}]
            }
        }));
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 15 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }
        {
            let mut c = harness.ctrl_state.lock();
            c.messages.push(json!({
                "id": "m-group",
                "text": "group-visible reply",
                "schedule_run": null
            }));
        }
        harness.emit_event(
            2,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], "group-visible reply");
        assert!(!sent.iter().any(|m| {
            m["text"]
                .as_str()
                .is_some_and(|t| t.contains("owner-only") || t.contains("preexisting"))
        }));
    }

    #[test]
    fn forum_thread_id_preserved_across_multiple_replies_in_one_turn() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 11,
                        "message_thread_id": 77,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot multi",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 11 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }

        // First reply while agent is State::Running.
        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("running", false)];
            c.messages
                .push(json!({"id": "m1", "text": "part one", "schedule_run": null}));
        }
        harness.emit_event(1, Event::Agents);
        harness.emit_event(
            2,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }

        // Second reply in the same turn, finishing into State::Input.
        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("input", false)];
            c.messages
                .push(json!({"id": "m2", "text": "part two", "schedule_run": null}));
        }
        harness.emit_event(3, Event::Agents);
        harness.emit_event(
            4,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.len() < 2 {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["text"], "part one");
        assert_eq!(sent[0]["message_thread_id"], 77);
        assert_eq!(sent[0]["reply_to_message_id"], 11);

        assert_eq!(sent[1]["text"], "part two");
        assert_eq!(sent[1]["message_thread_id"], 77);
        assert!(sent[1].get("reply_to_message_id").is_none());
    }

    #[test]
    fn conflicted_groups_refuse_prompt_and_reply_delivery() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 30,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot run",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [
                    {"chat_id": -1001, "title": "^backend-api$"},
                    {"chat_id": -1002, "project": "vendetta", "title": "^backend-"}
                ]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().alerts.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }

        // Also emit a transcript message while conflicted: cursor advances, no reply posted.
        {
            let mut c = harness.ctrl_state.lock();
            c.messages
                .push(json!({"id": "m-conf", "text": "must not deliver", "schedule_run": null}));
        }
        harness.emit_event(
            1,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor < 1 {
            thread::sleep(Duration::from_millis(15));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        let prompts = harness.ctrl_state.lock().prompts.clone();
        let reactions = harness.bot_state.lock().reactions.clone();
        let alerts = harness.ctrl_state.lock().alerts.clone();
        harness.finish();

        assert!(
            prompts.is_empty(),
            "conflicted group must not submit prompts"
        );
        assert!(
            reactions
                .iter()
                .any(|r| r["message_id"] == 30 && r["reaction"][0]["emoji"] == "👎")
        );
        assert!(
            alerts
                .iter()
                .any(|a| a["text"].as_str().is_some_and(|t| t.contains("conflicts")))
        );
        assert!(sent.is_empty(), "the group is told nothing: {sent:?}");
    }

    #[test]
    fn outbound_queue_retries_429_without_losing_tail_chunks_and_drops_uncertain() {
        let bot_state = Arc::new(Mutex::new(MockBotState {
            // Two consecutive 429s cause BotClient::request to return Refused { retry_after: Some(1s) }.
            send_scripted_errors: VecDeque::from([
                (
                    429,
                    json!({
                        "ok": false,
                        "error_code": 429,
                        "description": "Too Many Requests",
                        "parameters": {"retry_after": 1}
                    }),
                ),
                (
                    429,
                    json!({
                        "ok": false,
                        "error_code": 429,
                        "description": "Too Many Requests",
                        "parameters": {"retry_after": 1}
                    }),
                ),
            ]),
            ..Default::default()
        }));
        let api_base = start_mock_bot_api(bot_state.clone());
        let token = format!("999:{}", "x".repeat(35));
        let stop = Arc::new(AtomicBool::new(false));
        let bot = BotClient::for_test(&token, &api_base, stop.clone()).unwrap();
        let mut tracker = BotMessageTracker::default();
        let heartbeat = Heartbeat::new("tg-group-test", Duration::from_secs(60));
        let mut queue: VecDeque<PendingSend> = VecDeque::new();

        // Two chunks: head + tail.
        let long_text = format!("{}\n\n{}", "A".repeat(3500), "B".repeat(1200));
        enqueue_plain(&mut queue, -1001, Some(55), Some(12), &long_text);
        assert_eq!(queue.len(), 2);

        let t0 = queue.front().unwrap().next_attempt_at;
        // First drain hits 429 -> chunk 1 stays at front with next_attempt_at > t0, chunk 2 preserved.
        drain_outbound_queue_at(&bot, &mut tracker, &mut queue, &heartbeat, t0);
        assert_eq!(queue.len(), 2);
        assert!(queue.front().unwrap().next_attempt_at >= t0 + Duration::from_secs(1));
        assert!(bot_state.lock().sent_messages.is_empty());

        // Before retry_after elapses, drain skips without calling Telegram again.
        drain_outbound_queue_at(
            &bot,
            &mut tracker,
            &mut queue,
            &heartbeat,
            t0 + Duration::from_millis(500),
        );
        assert_eq!(queue.len(), 2);
        assert!(bot_state.lock().sent_messages.is_empty());

        // After retry_after elapses, both chunks deliver in order.
        drain_outbound_queue_at(
            &bot,
            &mut tracker,
            &mut queue,
            &heartbeat,
            t0 + Duration::from_millis(1100),
        );
        assert!(queue.is_empty());
        let sent = bot_state.lock().sent_messages.clone();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["reply_to_message_id"], 12);
        assert_eq!(sent[0]["message_thread_id"], 55);
        assert!(sent[1].get("reply_to_message_id").is_none());
        assert_eq!(sent[1]["message_thread_id"], 55);

        // Permanent 400 and uncertain 500 errors are dropped immediately, never replayed.
        bot_state.lock().send_scripted_errors.push_back((
            400,
            json!({"ok": false, "error_code": 400, "description": "Bad Request: chat not found"}),
        ));
        bot_state.lock().send_scripted_errors.push_back((
            500,
            json!({"ok": false, "error_code": 500, "description": "Internal server error"}),
        ));
        enqueue_plain(&mut queue, -1001, None, None, "permanent fail");
        enqueue_plain(&mut queue, -1001, None, None, "uncertain fail");
        drain_outbound_queue(&bot, &mut tracker, &mut queue, &heartbeat);
        assert!(queue.is_empty());
        assert_eq!(bot_state.lock().sent_messages.len(), 2);
    }

    fn sample_history_entry() -> Value {
        serde_json::to_value(HistoryListing {
            entry: vendetta_protocol::history::Entry {
                boot: "b".into(),
                server: String::new(),
                managed: true,
                pane: String::new(),
                tmux_session: String::new(),
                provider: "codex".into(),
                pid: 10,
                process_start: "9".into(),
                session_id: "s1".into(),
                cwd: "/tmp".into(),
                session_file: String::new(),
                session_profile_id: None,
                exited: true,
                state: State::Idle,
                activity: None,
                detail: String::new(),
                background: Vec::new(),
                updated_ms: 100,
                title: "backend-api".into(),
                project: "vendetta".into(),
                tab: String::new(),
            },
            id: "ag-1".into(),
            project_id: "p1".into(),
            project_name: Some("Vendetta".into()),
            checkout: None,
            branch: None,
            exited: true,
            starting: false,
            resumed: false,
            named: true,
            conversation_key: "conv-1".into(),
            process_key: "proc-1".into(),
            master: false,
            manager: false,
            managers: Vec::new(),
            muted: false,
            kept: false,
            team_working: false,
            team_updates: None,
            ephemeral: false,
            deletes_ms: None,
            created_ms: None,
            declared: None,
            annotations: Default::default(),
            picture: None,
            sandbox: None,
            worker: None,
            shared: None,
        })
        .unwrap()
    }

    #[test]
    fn immediate_read_after_submitted_delivers_fast_post_resume_reply() {
        let history_entry = sample_history_entry();
        let harness = TestHarness::start(
            MockControlState {
                agents: Vec::new(),
                history: vec![history_entry],
                resume_into_agent: Some(sample_agent("input", false)),
                // Appends reply immediately inside plugin_prompt WITHOUT emitting Event::Transcript!
                append_reply_on_prompt: Some(
                    json!({"id": "m-fast", "text": "fast post-resume reply", "schedule_run": null}),
                ),
                messages: vec![json!({"id": "old-0", "text": "old", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 44,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot wake up",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], "fast post-resume reply");
        assert_eq!(sent[0]["reply_to_message_id"], 44);
    }

    #[test]
    fn a_reply_read_before_the_agent_lists_busy_keeps_the_turn_for_its_later_replies() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                // The first reply is in the transcript while the agent still lists idle.
                append_reply_on_prompt: Some(
                    json!({"id": "m1", "text": "part one", "schedule_run": null}),
                ),
                agents_after_reply_read: Some(vec![sample_agent("running", false)]),
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 12,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot two parts",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }

        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("input", false)];
            c.messages
                .push(json!({"id": "m2", "text": "part two", "schedule_run": null}));
        }
        harness.emit_event(1, Event::Agents);
        harness.emit_event(
            2,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.len() < 2 {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        let texts: Vec<_> = sent.iter().map(|m| m["text"].clone()).collect();
        assert_eq!(texts, vec![json!("part one"), json!("part two")]);
    }

    /// The agent runs the group's turn, and the loop has seen it running.
    fn seen_running(harness: &TestHarness, seq: u64) {
        harness.ctrl_state.lock().agents = vec![sample_agent("running", false)];
        harness.emit_event(seq, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.persisted_state()["active_turns"]["conv-1"]["seen_busy"] != true
        {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(
            harness.persisted_state()["active_turns"]["conv-1"]["seen_busy"],
            true,
            "the loop must see the agent running"
        );
    }

    /// A group turn that ran and went idle without a reply, within its finishing grace.
    fn quiet_group_turn_in_grace(transcript: Option<Vec<Value>>) -> TestHarness {
        quiet_group_turn_in_grace_with(
            MockControlState {
                transcript,
                ..Default::default()
            },
            "@grp_bot quiet task",
            Duration::from_millis(20),
        )
    }

    fn quiet_group_turn_in_grace_with(
        control: MockControlState,
        text: &str,
        read_retry: Duration,
    ) -> TestHarness {
        let harness = TestHarness::start_with_config(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                ..control
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 70,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": text,
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
            PollConfig {
                poll_timeout_secs: 0,
                event_wait: Duration::from_millis(20),
                typing_interval: Duration::from_secs(60),
                finishing_turn_grace: FINISHING_TURN_GRACE,
                read_retry,
                ..Default::default()
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 70 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }
        seen_running(&harness, 1);
        harness.ctrl_state.lock().agents = vec![sample_agent("input", false)];
        harness.emit_event(2, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.persisted_state()["active_turns"]["conv-1"]["idle_since_ms"].is_null()
        {
            thread::sleep(Duration::from_millis(15));
        }
        assert!(
            harness.persisted_state()["active_turns"]["conv-1"]["idle_since_ms"].is_u64(),
            "the group turn must be in its finishing grace"
        );
        harness
    }

    #[test]
    fn a_turn_starting_in_the_grace_ends_the_group_turn_before_its_replies_are_read() {
        let harness = quiet_group_turn_in_grace(None);

        // Hold the loop in a read during the grace, and write the agent list's change and the
        // transcript's before that read's answer: the loop takes them in one batch.
        let (held_tx, held) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        harness.ctrl_state.lock().hold_next_read = Some((held_tx, release_rx));
        held.recv_timeout(Duration::from_secs(3)).unwrap();
        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("running", false)];
            c.messages.push(
                json!({"id": "m-next", "text": "answer to another prompt", "schedule_run": null}),
            );
        }
        harness.emit_event(3, Event::Agents);
        harness.emit_event(
            4,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        release.send(()).unwrap();

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.persisted_turns() != 0
            && harness.bot_state.lock().sent_messages.is_empty()
        {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        let ended = harness.persisted_turns() == 0;
        harness.finish();

        assert!(sent.is_empty(), "{sent:?}");
        assert!(ended, "the group turn must end");
    }

    #[test]
    fn replies_after_a_later_prompt_stay_out_of_the_group_though_its_turn_was_never_seen() {
        let harness = quiet_group_turn_in_grace(Some(Vec::new()));

        // The agent wrote the group's late reply, then took another prompt and answered it,
        // all while it listed idle.
        let reply = |text: &str| {
            json!({
                "owner": false,
                "text": text,
                "ts_ms": 0,
                "key": 100,
                "anchor": vendetta_protocol::reference::reply_anchor(text)
            })
        };
        {
            let mut c = harness.ctrl_state.lock();
            let transcript = c.transcript.as_mut().unwrap();
            transcript.push(reply("late group reply"));
            transcript
                .push(json!({"owner": true, "text": "another prompt", "ts_ms": 0, "key": 101}));
            transcript.push(reply("answer to another prompt"));
            c.messages
                .push(json!({"id": "m1", "text": "late group reply", "schedule_run": null}));
            c.messages.push(
                json!({"id": "m2", "text": "answer to another prompt", "schedule_run": null}),
            );
        }
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.persisted_turns() != 0 {
            thread::sleep(Duration::from_millis(15));
        }
        let ended = harness.persisted_turns() == 0;
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        let texts: Vec<_> = sent.iter().map(|m| m["text"].clone()).collect();
        assert_eq!(texts, vec![json!("late group reply")]);
        assert!(ended, "the group turn must end");
    }

    /// The owner sends `words`, the agent takes them, and its reply, if any, is read.
    fn owner_sends(control: &mut MockControlState, words: &str, reply: Option<&str>) {
        let entry = listed(&control.listing, words, "owner");
        control.listing.push(entry);
        if let Some(entries) = control.transcript.as_mut() {
            entries.push(json!({
                "owner": true,
                "text": words,
                "ts_ms": vendetta_protocol::now_ms(),
                "key": NEXT_KEY.fetch_add(1, Ordering::Relaxed)
            }));
            if let Some(reply) = reply {
                entries.push(history_reply(reply));
            }
        }
        if let Some(reply) = reply {
            control
                .messages
                .push(json!({"id": "m-copy", "text": reply, "schedule_run": null}));
        }
    }

    /// A final reply as `read_agent_history` lists it.
    static NEXT_KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);

    /// The next `prompts` listing entry: a prompt the agent took, by `kind`.
    fn listed(listing: &[Value], text: &str, kind: &str) -> Value {
        json!({
            "prompt": format!("1-{}", listing.len() + 1),
            "conversation_key": "conv-1",
            "delivery": "read",
            "changed_ms": vendetta_protocol::now_ms(),
            "origin": {"kind": kind},
            "text_hash": vendetta_protocol::reference::prompt_hash(text)
        })
    }

    /// A `read_agent_messages` reference marking a message as a final reply.
    fn final_reference() -> Value {
        json!({
            "provider": "claude", "session_id": "s", "conversation": "c", "path": "/t",
            "record_id": "r", "digest": "d", "offset": 0, "device": 0, "inode": 0
        })
    }

    fn history_reply(text: &str) -> Value {
        json!({
            "owner": false,
            "text": text,
            "ts_ms": vendetta_protocol::now_ms(),
            "key": NEXT_KEY.fetch_add(1, Ordering::Relaxed),
            "anchor": vendetta_protocol::reference::reply_anchor(text)
        })
    }

    /// Adds a late reply to the group's prompt to the transcript, tells the loop, and waits
    /// until the turn has ended; what the group was sent.
    fn late_reply_sent(harness: TestHarness) -> Vec<Value> {
        {
            let mut c = harness.ctrl_state.lock();
            c.transcript
                .as_mut()
                .unwrap()
                .push(history_reply("late group reply"));
            c.messages
                .push(json!({"id": "m1", "text": "late group reply", "schedule_run": null}));
        }
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.persisted_turns() != 0 {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();
        sent.iter().map(|m| m["text"].clone()).collect()
    }

    #[test]
    fn a_later_prompt_with_the_group_prompts_words_still_ends_the_group_turn() {
        let harness = quiet_group_turn_in_grace(Some(Vec::new()));
        {
            let mut c = harness.ctrl_state.lock();
            let same = c.prompts.last().unwrap()["text"].clone();
            let transcript = c.transcript.as_mut().unwrap();
            transcript.push(json!({
                "owner": true,
                "text": same,
                "ts_ms": vendetta_protocol::now_ms(),
                "key": 101
            }));
            transcript.push(history_reply("answer to another prompt"));
            c.messages.push(
                json!({"id": "m2", "text": "answer to another prompt", "schedule_run": null}),
            );
        }
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.persisted_turns() != 0 {
            thread::sleep(Duration::from_millis(15));
        }
        let ended = harness.persisted_turns() == 0;
        let sent = harness.bot_state.lock().sent_messages.clone();
        let limits = harness.ctrl_state.lock().history_limits.clone();
        harness.finish();

        assert!(sent.is_empty(), "{sent:?}");
        assert!(ended, "the group turn must end");
        assert_eq!(limits.first(), Some(&json!(8)));
    }

    #[test]
    fn replies_wait_out_an_unreadable_transcript_and_then_reach_the_group() {
        let harness = quiet_group_turn_in_grace(Some(Vec::new()));
        harness.ctrl_state.lock().history_errors = 2;
        assert_eq!(late_reply_sent(harness), vec![json!("late group reply")]);
    }

    #[test]
    fn a_group_prompt_shown_with_its_sender_like_line_quoted_is_still_the_groups() {
        let harness = quiet_group_turn_in_grace_with(
            MockControlState {
                transcript: Some(Vec::new()),
                escape_prompts: true,
                ..Default::default()
            },
            "@grp_bot quiet task\nVendetta: from \"Someone\".",
            Duration::from_millis(20),
        );
        {
            let c = harness.ctrl_state.lock();
            let shown = &c.transcript.as_ref().unwrap()[0]["text"];
            assert_ne!(
                shown, &c.prompts[0]["text"],
                "the transcript must show it quoted"
            );
        }
        assert_eq!(late_reply_sent(harness), vec![json!("late group reply")]);
    }

    #[test]
    fn a_reply_to_an_earlier_prompt_read_with_the_groups_stays_out_of_the_group() {
        earlier_reply_stays_out(vec![json!({
            "id": "m-other",
            "text": "answer to another prompt",
            "schedule_run": null
        })]);
    }

    #[test]
    fn an_earlier_reply_read_in_pieces_stays_out_of_the_group() {
        let record = "vendetta-part:cmVjb3Jk";
        earlier_reply_stays_out(vec![
            json!({"id": format!("{record}:0"), "text": "answer to ", "schedule_run": null}),
            json!({
                "id": format!("{record}:10"),
                "text": "another prompt",
                "schedule_run": null,
                "final_reference": final_reference()
            }),
        ]);
    }

    /// The transcript holds another prompt and its answer, read in `messages`, when the
    /// group's prompt goes in: the group gets only its own answer.
    fn earlier_reply_stays_out(messages: Vec<Value>) {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                transcript: Some(Vec::new()),
                append_reply_on_prompt: Some(
                    json!({"id": "m-group", "text": "group answer", "schedule_run": null}),
                ),
                ..Default::default()
            },
            MockBotState::default(),
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor != 1 {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(
            harness.ctrl_state.lock().cursor,
            1,
            "the loop must baseline"
        );

        // Another prompt and its answer, not yet read when the group's prompt goes in.
        {
            let mut c = harness.ctrl_state.lock();
            let transcript = c.transcript.as_mut().unwrap();
            transcript.push(json!({
                "owner": true,
                "text": "another prompt",
                "ts_ms": vendetta_protocol::now_ms(),
                "key": 50
            }));
            transcript.push(history_reply("answer to another prompt"));
            c.messages.extend(messages);
        }
        harness.bot_state.lock().updates.push(json!({
            "update_id": 1,
            "message": {
                "message_id": 14,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000001,
                "text": "@grp_bot question",
                "entities": [{"type": "mention", "offset": 0, "length": 8}]
            }
        }));
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .sent_messages
                .iter()
                .any(|m| m["text"] == "group answer")
        {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        let texts: Vec<_> = sent.iter().map(|m| m["text"].clone()).collect();
        assert_eq!(texts, vec![json!("group answer")]);
    }

    #[test]
    fn a_command_taken_after_the_groups_prompt_ends_its_turn_before_the_transcript_shows_it() {
        let harness = quiet_group_turn_in_grace(Some(Vec::new()));
        let reads_before = {
            let mut c = harness.ctrl_state.lock();
            let entry = listed(&c.listing, "/review", "owner");
            c.listing.push(entry);
            // The answer is in the transcript; the command that asked for it isn't shown yet.
            c.transcript
                .as_mut()
                .unwrap()
                .push(history_reply("review findings"));
            c.messages
                .push(json!({"id": "m-review", "text": "review findings", "schedule_run": null}));
            c.history_reads_at.len()
        };
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        // It reads, and reads again, and posts nothing while it can't tell.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().history_reads_at.len() < reads_before + 6
        {
            thread::sleep(Duration::from_millis(15));
        }
        assert!(harness.bot_state.lock().sent_messages.is_empty());
        assert_eq!(harness.persisted_turns(), 1, "the group turn waits");

        // The transcript shows the command where the agent took it.
        {
            let mut c = harness.ctrl_state.lock();
            let transcript = c.transcript.as_mut().unwrap();
            let at = transcript.len() - 1;
            transcript.insert(
                at,
                json!({
                    "owner": true,
                    "text": "/review",
                    "ts_ms": vendetta_protocol::now_ms(),
                    "key": NEXT_KEY.fetch_add(1, Ordering::Relaxed)
                }),
            );
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.persisted_turns() != 0 {
            thread::sleep(Duration::from_millis(15));
        }
        let ended = harness.persisted_turns() == 0;
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert!(sent.is_empty(), "{sent:?}");
        assert!(ended, "the group turn must end");
    }

    #[test]
    fn the_owners_copy_of_the_groups_words_sent_just_before_it_is_not_the_groups() {
        let harness = quiet_group_turn_in_grace_with(
            MockControlState {
                transcript: Some(Vec::new()),
                owner_copy_before_prompt: Some("answer to the owner".into()),
                ..Default::default()
            },
            "@grp_bot quiet task",
            Duration::from_millis(20),
        );
        assert_eq!(late_reply_sent(harness), vec![json!("late group reply")]);
    }

    #[test]
    fn the_owners_copy_sent_between_the_reads_before_the_groups_prompt_is_never_posted() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                transcript: Some(Vec::new()),
                owner_copy_after_first_read: Some((
                    "[Telegram @alice]: quiet task".into(),
                    "answer to the owner".into(),
                )),
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 70,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot quiet task",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );
        // The owner's reply is read once the group's prompt is in.
        let read = || {
            let c = harness.ctrl_state.lock();
            !c.prompts.is_empty() && c.cursor == c.messages.len() && c.history_reads_at.len() >= 2
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !read() {
            thread::sleep(Duration::from_millis(15));
        }
        {
            let c = harness.ctrl_state.lock();
            assert!(c.owner_copy_after_first_read.is_none());
            assert_eq!(c.cursor, c.messages.len(), "the owner's reply must be read");
        }
        // The loop has dealt with that read once it takes a later event.
        let calls = harness.ctrl_state.lock().list_agents_calls;
        harness.emit_event(2, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().list_agents_calls == calls {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();
        assert!(sent.is_empty(), "{sent:?}");
    }

    /// A quiet group turn whose transcript then shows `entries` after the group's prompt, with
    /// the `messages` read: whether the turn ended, and what the group was sent.
    fn after_the_groups_prompt(
        harness: TestHarness,
        entries: Vec<Value>,
        messages: Vec<Value>,
    ) -> (bool, Vec<Value>) {
        {
            let mut c = harness.ctrl_state.lock();
            c.transcript.as_mut().unwrap().extend(entries);
            c.messages.extend(messages);
        }
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.persisted_turns() != 0
            && harness.bot_state.lock().sent_messages.is_empty()
        {
            thread::sleep(Duration::from_millis(15));
        }
        let ended = harness.persisted_turns() == 0;
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();
        (ended, sent)
    }

    #[test]
    fn input_the_history_shows_no_prompt_for_ends_the_groups_replies() {
        let harness = quiet_group_turn_in_grace(Some(Vec::new()));
        let (ended, sent) = after_the_groups_prompt(
            harness,
            vec![
                json!({
                    "owner": true,
                    "text": "",
                    "ts_ms": vendetta_protocol::now_ms(),
                    "key": NEXT_KEY.fetch_add(1, Ordering::Relaxed),
                    "hidden": true
                }),
                history_reply("answer to a command"),
            ],
            vec![json!({"id": "m-cmd", "text": "answer to a command", "schedule_run": null})],
        );
        assert!(sent.is_empty(), "{sent:?}");
        assert!(ended, "the group turn must end");
    }

    /// The listing gains `entry` after the group's prompt, and the transcript a reply the
    /// prompt that came after asked for: the group gets none of it while the transcript
    /// doesn't show where that prompt went in.
    fn a_later_prompt_not_yet_shown_holds_the_reply(harness: TestHarness, entry: Value) {
        let reads_before = {
            let mut c = harness.ctrl_state.lock();
            c.listing.push(entry);
            c.transcript
                .as_mut()
                .unwrap()
                .push(history_reply("answer to another prompt"));
            c.messages.push(
                json!({"id": "m-other", "text": "answer to another prompt", "schedule_run": null}),
            );
            c.history_reads_at.len()
        };
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().history_reads_at.len() < reads_before + 6
            && harness.bot_state.lock().sent_messages.is_empty()
        {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        let turns = harness.persisted_turns();
        harness.finish();
        assert!(sent.is_empty(), "{sent:?}");
        assert_eq!(turns, 1, "the group turn waits");
    }

    #[test]
    fn a_later_prompt_still_waiting_holds_the_reply() {
        let harness = quiet_group_turn_in_grace(Some(Vec::new()));
        let entry = {
            let c = harness.ctrl_state.lock();
            let mut entry = listed(&c.listing, "another prompt", "owner");
            entry["delivery"] = json!("waiting");
            entry
        };
        a_later_prompt_not_yet_shown_holds_the_reply(harness, entry);
    }

    #[test]
    fn a_later_prompt_with_the_words_of_one_before_the_groups_holds_the_reply() {
        let harness = quiet_group_turn_in_grace_with(
            MockControlState {
                transcript: Some(Vec::new()),
                prompt_before_ours: Some("another prompt".into()),
                ..Default::default()
            },
            "@grp_bot quiet task",
            Duration::from_millis(20),
        );
        let entry = listed(
            &harness.ctrl_state.lock().listing,
            "another prompt",
            "owner",
        );
        a_later_prompt_not_yet_shown_holds_the_reply(harness, entry);
    }

    #[test]
    fn an_idle_agents_turn_reads_again_only_after_the_retry_interval() {
        let retry = Duration::from_millis(600);
        let harness = quiet_group_turn_in_grace_with(
            MockControlState {
                transcript: Some(Vec::new()),
                ..Default::default()
            },
            "@grp_bot quiet task",
            retry,
        );
        let ctrl = harness.ctrl_state.clone();
        let reads_before = {
            let mut c = ctrl.lock();
            c.history_errors = 1;
            c.history_reads_at.len()
        };
        assert_eq!(late_reply_sent(harness), vec![json!("late group reply")]);

        let reads = ctrl.lock().history_reads_at[reads_before..].to_vec();
        assert!(reads.len() >= 2, "{} reads", reads.len());
        let gap = reads[1] - reads[0];
        assert!(gap >= retry, "read again after {gap:?}");
    }

    #[test]
    fn a_transcript_clock_behind_the_hosts_still_shows_the_groups_prompt() {
        let lag = 60_000;
        let harness = quiet_group_turn_in_grace_with(
            MockControlState {
                transcript: Some(vec![json!({
                    "owner": true,
                    "text": "an earlier prompt",
                    "ts_ms": vendetta_protocol::now_ms() - lag,
                    "key": 50
                })]),
                transcript_clock_lag_ms: lag,
                ..Default::default()
            },
            "@grp_bot quiet task",
            Duration::from_millis(20),
        );
        assert_eq!(late_reply_sent(harness), vec![json!("late group reply")]);
    }

    #[test]
    fn a_turn_done_at_submit_posts_what_it_wrote_between_the_reads() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                append_reply_on_prompt: Some(
                    json!({"id": "m1", "text": "part one", "schedule_run": null}),
                ),
                append_after_reply_read: Some(
                    json!({"id": "m2", "text": "part two", "schedule_run": null}),
                ),
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 13,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot quick",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.len() < 2 {
            thread::sleep(Duration::from_millis(15));
        }
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        let texts: Vec<_> = sent.iter().map(|m| m["text"].clone()).collect();
        assert_eq!(texts, vec![json!("part one"), json!("part two")]);
    }

    #[test]
    fn prompt_after_a_poll_error_reaches_the_agent_and_approval_stays_out_of_the_group() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                ..Default::default()
            },
            MockBotState {
                fail_get_updates_remaining: 1,
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 70,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot after the error",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().prompts.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }
        // The agent asks the owner for approval: the owner's own alert covers it.
        let lists_before = harness.ctrl_state.lock().list_agents_calls;
        harness.ctrl_state.lock().agents = vec![sample_agent("approval", false)];
        harness.emit_event(1, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().list_agents_calls == lists_before
        {
            thread::sleep(Duration::from_millis(15));
        }
        let prompts = harness.ctrl_state.lock().prompts.clone();
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(prompts.len(), 1);
        assert!(sent.is_empty(), "{sent:?}");
    }

    #[test]
    fn active_turn_survives_turn_reply_ttl_while_busy_and_expires_once_idle() {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("ctrl.sock");
        let ctrl_state = Arc::new(Mutex::new(MockControlState {
            agents: vec![sample_agent("running", false)],
            messages: vec![
                json!({"id": "m-long", "text": "long-running reply", "schedule_run": null}),
            ],
            ..Default::default()
        }));
        start_mock_control(&sock, ctrl_state);
        let feed = Client::connect(&sock, PLUGIN).unwrap();

        let bot_state = Arc::new(Mutex::new(MockBotState::default()));
        let api_base = start_mock_bot_api(bot_state);
        let token = format!("999:{}", "x".repeat(35));
        let stop = Arc::new(AtomicBool::new(false));
        let bot = BotClient::for_test(&token, &api_base, stop).unwrap();
        let heartbeat = Heartbeat::new("tg-group-ttl-test", Duration::from_secs(60));

        let binding: GroupBinding = serde_json::from_value(json!({
            "chat_id": -1001,
            "title": "^backend-api$"
        }))
        .unwrap();
        let bindings = vec![&binding];
        let agent_running: AgentInfo =
            serde_json::from_value(sample_agent("running", false)).unwrap();
        let agent_approval: AgentInfo =
            serde_json::from_value(sample_agent("approval", false)).unwrap();
        let agent_question: AgentInfo =
            serde_json::from_value(sample_agent("input", true)).unwrap();
        let agent_idle: AgentInfo = serde_json::from_value(sample_agent("input", false)).unwrap();

        let resolved_running = resolve_all_bindings(&bindings, &[agent_running], &[]);
        let resolved_approval = resolve_all_bindings(&bindings, &[agent_approval], &[]);
        let resolved_question = resolve_all_bindings(&bindings, &[agent_question], &[]);
        let resolved_idle = resolve_all_bindings(&bindings, &[agent_idle], &[]);

        let t0 = Instant::now();
        let mut active_turns = HashMap::new();
        active_turns.insert(
            "conv-1".to_owned(),
            GroupTurn {
                chat_id: -1001,
                thread_id: Some(77),
                reply_to_message_id: Some(11),
                idle_since: None,
                last_typing_at: None,
                submitted: true,
                seen_busy: false,
                replied: false,
                started_ms: now_ms(),
                prompt_hashes: Vec::new(),
                prompt_before: None,
                listed: Listed::default(),
                read_deferred_at: None,
            },
        );

        // Well past TURN_REPLY_TTL from started_at while State::Running -> turn stays active.
        let t1 = t0 + TURN_REPLY_TTL + Duration::from_secs(120);
        refresh_typing_at(
            &bot,
            &resolved_running,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t1,
        );
        assert!(active_turns.contains_key("conv-1"));
        assert_eq!(active_turns["conv-1"].idle_since, None);

        // Also stays active while waiting on State::Approval and question_pending.
        let t2 = t1 + TURN_REPLY_TTL + Duration::from_secs(120);
        refresh_typing_at(
            &bot,
            &resolved_approval,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t2,
        );
        assert!(active_turns.contains_key("conv-1"));
        assert_eq!(active_turns["conv-1"].idle_since, None);

        let t3 = t2 + TURN_REPLY_TTL + Duration::from_secs(120);
        refresh_typing_at(
            &bot,
            &resolved_question,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t3,
        );
        assert!(active_turns.contains_key("conv-1"));
        assert_eq!(active_turns["conv-1"].idle_since, None);

        // Completing the long-running turn still delivers the reply to the group.
        let mut cursors = HashMap::from([("conv-1".to_owned(), "0".to_owned())]);
        let mut outbound_queue = VecDeque::new();
        deliver_for_conversation(
            &feed,
            &mut outbound_queue,
            "conv-1",
            "ag-1",
            Path::new("/tmp"),
            false,
            false,
            false,
            &mut cursors,
            &mut active_turns,
            &heartbeat,
        );
        assert_eq!(outbound_queue.len(), 1);
        match &outbound_queue[0].payload {
            OutboundPayload::Chunk(chunk) => assert_eq!(chunk.text, "long-running reply"),
            _ => panic!("expected Chunk payload"),
        }
        assert_eq!(outbound_queue[0].thread_id, Some(77));
        assert_eq!(outbound_queue[0].reply_to_message_id, Some(11));
        assert!(!active_turns.contains_key("conv-1"));

        // A submitted turn that has not been seen busy uses TURN_REPLY_TTL while idle.
        active_turns.insert(
            "conv-1".to_owned(),
            GroupTurn {
                chat_id: -1001,
                thread_id: None,
                reply_to_message_id: Some(12),
                idle_since: None,
                last_typing_at: None,
                submitted: true,
                seen_busy: false,
                replied: false,
                started_ms: now_ms(),
                prompt_hashes: Vec::new(),
                prompt_before: None,
                listed: Listed::default(),
                read_deferred_at: None,
            },
        );
        refresh_typing_at(
            &bot,
            &resolved_idle,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t3,
        );
        assert_eq!(active_turns["conv-1"].idle_since, Some(t3));

        let t4 = t3 + TURN_REPLY_TTL - Duration::from_secs(5);
        refresh_typing_at(
            &bot,
            &resolved_idle,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t4,
        );
        assert!(active_turns.contains_key("conv-1"));

        refresh_typing_at(
            &bot,
            &resolved_idle,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t3 + TURN_REPLY_TTL,
        );
        assert!(!active_turns.contains_key("conv-1"));

        // Once seen busy after Submitted, returning to idle keeps the turn for FINISHING_TURN_GRACE
        // so late transcripts arriving after State::Input are still delivered, then retires it.
        active_turns.insert(
            "conv-1".to_owned(),
            GroupTurn {
                chat_id: -1001,
                thread_id: None,
                reply_to_message_id: Some(13),
                idle_since: None,
                last_typing_at: None,
                submitted: true,
                seen_busy: false,
                replied: false,
                started_ms: now_ms(),
                prompt_hashes: Vec::new(),
                prompt_before: None,
                listed: Listed::default(),
                read_deferred_at: None,
            },
        );
        refresh_typing_at(
            &bot,
            &resolved_running,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t4,
        );
        assert!(active_turns["conv-1"].seen_busy);
        assert_eq!(active_turns["conv-1"].idle_since, None);

        let t5 = t4 + Duration::from_secs(1);
        refresh_typing_at(
            &bot,
            &resolved_idle,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t5,
        );
        assert!(active_turns.contains_key("conv-1"));
        assert_eq!(active_turns["conv-1"].idle_since, Some(t5));

        refresh_typing_at(
            &bot,
            &resolved_idle,
            &mut active_turns,
            TYPING_INTERVAL,
            FINISHING_TURN_GRACE,
            t5 + FINISHING_TURN_GRACE,
        );
        assert!(!active_turns.contains_key("conv-1"));
    }

    #[test]
    fn empty_group_turn_retires_after_grace_and_does_not_leak_subsequent_owner_reply() {
        let harness = TestHarness::start_with_config(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 60,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot run silent task",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
            PollConfig {
                poll_timeout_secs: 0,
                event_wait: Duration::from_millis(20),
                typing_interval: Duration::from_secs(60),
                finishing_turn_grace: Duration::from_millis(80),
                ..Default::default()
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 60 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }

        // Agent runs the group turn (`Running`), then finishes (`Input`) with NO text reply.
        seen_running(&harness, 1);
        harness.ctrl_state.lock().agents = vec![sample_agent("input", false)];
        harness.emit_event(2, Event::Agents);
        // The owner reply comes once the loop has retired the empty turn: until then, a message
        // is a late reply to the group, however long ago the agent went idle.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.persisted_turns() != 0 {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(harness.persisted_turns(), 0, "empty group turn must retire");

        // Next, owner sends a private prompt and agent replies; it must NOT leak to the group,
        // and a follow-up group prompt must NOT be blocked as busy.
        {
            let mut c = harness.ctrl_state.lock();
            c.messages.push(json!({
                "id": "m-owner",
                "text": "private owner answer",
                "schedule_run": null
            }));
        }
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor < 2 {
            thread::sleep(Duration::from_millis(15));
        }

        harness.bot_state.lock().updates.push(json!({
            "update_id": 2,
            "message": {
                "message_id": 61,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000005,
                "text": "@grp_bot follow-up question",
                "entities": [{"type": "mention", "offset": 0, "length": 8}]
            }
        }));
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().prompts.len() < 2 {
            thread::sleep(Duration::from_millis(15));
        }

        let prompts = harness.ctrl_state.lock().prompts.clone();
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(prompts.len(), 2, "second group prompt must not be blocked");
        assert!(!sent.iter().any(|m| {
            m["text"]
                .as_str()
                .is_some_and(|t| t.contains("private owner answer"))
        }));
    }

    #[test]
    fn busy_agent_holds_group_prompt_until_idle_and_prevents_owner_turn_leak() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("running", false)],
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 50,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot interfere",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 50 && r["reaction"][0]["emoji"] == "👀")
        {
            thread::sleep(Duration::from_millis(15));
        }
        assert!(
            harness.ctrl_state.lock().prompts.is_empty(),
            "busy agent must not receive PluginPrompt"
        );

        // Owner's running turn completes and writes a reply: it must NOT leak to the group, and
        // the waiting message goes to the now idle agent.
        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("input", false)];
            c.messages.push(json!({
                "id": "m-owner",
                "text": "owner-only secret reply",
                "schedule_run": null
            }));
        }
        harness.emit_event(1, Event::Agents);
        harness.emit_event(
            2,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().prompts.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        let prompts = harness.ctrl_state.lock().prompts.clone();
        harness.finish();

        assert_eq!(prompts.len(), 1);
        assert!(
            prompts[0]["text"]
                .as_str()
                .is_some_and(|t| t.contains("interfere"))
        );
        assert!(sent.is_empty(), "the group is told nothing: {sent:?}");
    }

    #[test]
    fn rejected_require_idle_prompt_clears_turn_and_prevents_owner_leak() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                reject_prompt_reason: Some("busy".into()),
                reject_every_prompt: true,
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 60,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot race",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        // Refused each time although listed idle: it waits for a fresh list, goes again, then
        // gives up and tells the owner.
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut lists = 0;
        while Instant::now() < deadline && harness.ctrl_state.lock().alerts.is_empty() {
            let waits = harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .filter(|r| r["message_id"] == 60 && r["reaction"][0]["emoji"] == "👀")
                .count();
            if waits > lists {
                assert_eq!(harness.ctrl_state.lock().prompts.len(), waits);
                lists = waits;
                harness.emit_event(100 + lists as u64, Event::Agents);
            }
            thread::sleep(Duration::from_millis(15));
        }

        // Owner's concurrent turn writes a reply; since PluginPrompt rejected, active_turns is clear.
        {
            let mut c = harness.ctrl_state.lock();
            c.messages.push(json!({
                "id": "m-owner",
                "text": "owner-only after race",
                "schedule_run": null
            }));
        }
        harness.emit_event(
            1,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor < 2 {
            thread::sleep(Duration::from_millis(15));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        let prompts = harness.ctrl_state.lock().prompts.clone();
        let reactions = harness.bot_state.lock().reactions.clone();
        let alerts = harness.ctrl_state.lock().alerts.clone();
        harness.finish();

        assert_eq!(prompts.len(), 1 + usize::from(MAX_REFUSALS));
        assert!(prompts.iter().all(|p| p["require_idle"] == true));
        assert!(
            reactions
                .iter()
                .any(|r| r["message_id"] == 60 && r["reaction"][0]["emoji"] == "👀")
        );
        assert_eq!(
            reactions.last().map(|r| r["reaction"][0]["emoji"].clone()),
            Some(json!("👎"))
        );
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["agent"], "conv-1");
        assert!(
            alerts[0]["text"]
                .as_str()
                .is_some_and(|t| t.contains("refused") && t.contains("busy"))
        );
        assert!(sent.is_empty(), "the group is told nothing: {sent:?}");
    }

    #[test]
    fn prompt_refused_once_waits_and_goes_again() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                reject_prompt_reason: Some("working".into()),
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 61,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot again",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        // Refused: it waits for a fresh agent list before it goes again.
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 61 && r["reaction"][0]["emoji"] == "👀")
        {
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(harness.ctrl_state.lock().prompts.len(), 1);
        harness.emit_event(1, Event::Agents);

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 61 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }
        let prompts = harness.ctrl_state.lock().prompts.clone();
        let reactions = harness.bot_state.lock().reactions.clone();
        let alerts = harness.ctrl_state.lock().alerts.clone();
        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(prompts.len(), 2);
        let emojis: Vec<_> = reactions
            .iter()
            .map(|r| r["reaction"][0]["emoji"].clone())
            .collect();
        assert_eq!(emojis, vec![json!("👀"), json!("👍")]);
        assert!(alerts.is_empty());
        assert!(sent.is_empty());
    }

    #[test]
    fn prepare_prompt_downloads_photo_and_document_into_private_cache() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::os::unix::fs::PermissionsExt;

        const TEST_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0xfc, 0xff, 0x1f, 0x00, 0x03, 0x03, 0x02, 0x00, 0xee, 0xa3, 0x45, 0x99,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let token = format!("123:{}", "a".repeat(35));
        thread::spawn(move || {
            for idx in 0..4 {
                let (mut stream, _) = listener.accept().unwrap();
                // The whole request: closing with part of it unread resets the connection,
                // which can drop the answer before the client reads it.
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request);
                    let complete = text.find("\r\n\r\n").is_some_and(|end| {
                        let length = text[..end]
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        request.len() >= end + 4 + length
                    });
                    if n == 0 || complete {
                        break;
                    }
                }
                let (ct, body): (&str, Vec<u8>) = match idx {
                    0 => (
                        "application/json",
                        serde_json::to_vec(&json!({
                            "ok": true,
                            "result": {
                                "file_id": "doc-1",
                                "file_unique_id": "u-doc-1",
                                "file_size": 5,
                                "file_path": "docs/spec.txt"
                            }
                        }))
                        .unwrap(),
                    ),
                    1 => ("application/octet-stream", b"hello".to_vec()),
                    2 => (
                        "application/json",
                        serde_json::to_vec(&json!({
                            "ok": true,
                            "result": {
                                "file_id": "photo-1",
                                "file_unique_id": "u-photo-1",
                                "file_size": TEST_PNG.len(),
                                "file_path": "photos/car.png"
                            }
                        }))
                        .unwrap(),
                    ),
                    _ => ("image/png", TEST_PNG.to_vec()),
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });

        let bot = BotClient::for_test(
            &token,
            &format!("http://{addr}"),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let media_dir = temp.path().join("state.media");
        let mut cache = PhotoCache::new(media_dir.clone()).unwrap();
        let media = InboundMedia {
            photos: vec![vendetta_chat_router::RemotePhoto {
                id: "photo-1".into(),
                unique_id: "u-photo-1".into(),
                size: Some(TEST_PNG.len() as u64),
            }],
            documents: vec![crate::telegram_io::GroupDocument {
                label: "Current document".into(),
                document: vendetta_chat_router::RemoteDocument {
                    id: "doc-1".into(),
                    unique_id: "u-doc-1".into(),
                    size: Some(5),
                    file_name: Some("spec.txt".into()),
                    mime_type: Some("text/plain".into()),
                    kept: false,
                    video: false,
                },
                caption: None,
            }],
            voices: Vec::new(),
        };

        let prompt = prepare_prompt_with_media(
            &bot,
            &mut cache,
            "[Telegram @alice]: дай ми стил кавър",
            &media,
        )
        .unwrap();
        assert!(prompt.contains("Original filename (quoted): \"spec.txt\""));
        assert!(prompt.contains(vendetta_protocol::PHOTO_FILE_LEAD));
        assert!(prompt.contains("дай ми стил кавър"));

        let entries: Vec<_> = std::fs::read_dir(&media_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(entries.len(), 2);
        for entry in entries {
            let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn limited_or_unknown_agent_holds_group_messages() {
        let binding: GroupBinding =
            serde_json::from_value(json!({"chat_id": -1001, "title": "^backend-api$"})).unwrap();
        let bindings = vec![&binding];
        for (state, busy) in [
            ("input", false),
            ("idle", false),
            ("limited", true),
            ("unknown", true),
            ("running", true),
        ] {
            let agent: AgentInfo = serde_json::from_value(sample_agent(state, false)).unwrap();
            let resolved = resolve_all_bindings(&bindings, &[agent], &[]);
            assert_eq!(
                binding_busy(&resolved.per_binding[0], &resolved, &HashMap::new()),
                busy,
                "{state}"
            );
        }
    }

    /// A worker no test here reaches.
    struct NullWorker;

    impl WorkerClient for NullWorker {
        fn subscribe(&self, _: &[Topic]) -> Result<()> {
            unreachable!()
        }
        fn call(&self, _: &str, _: Value) -> Result<Value> {
            unreachable!()
        }
        fn call_timeout(&self, _: &str, _: Value, _: Duration) -> Result<Value> {
            unreachable!()
        }
        fn next_event(&self, _: Duration) -> Result<Option<Event>> {
            unreachable!()
        }
        fn drain_events(&self) -> Result<Vec<Event>> {
            unreachable!()
        }
        fn closed(&self) -> bool {
            false
        }
    }

    #[test]
    fn flush_pending_albums_gathers_addressed_and_drops_unaddressed() {
        let token = format!("123:{}", "a".repeat(35));
        let bot = BotClient::for_test(
            &token,
            "http://127.0.0.1:1",
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        let settings: Settings = serde_json::from_value(json!({
            "token": {"env": "UNUSED"},
            "allowed_user_ids": [42],
            "groups": [{
                "chat_id": -1001,
                "title": "worker"
            }]
        }))
        .unwrap();
        let mut agent: AgentInfo = serde_json::from_value(sample_agent("idle", false)).unwrap();
        agent.title = "worker".into();
        let agents = vec![agent];
        let resolved = resolve_current(&settings, &agents, &[]);
        let cursors = HashMap::new();
        let mut pending_albums = HashMap::new();
        let now = Instant::now();
        let old = now - Duration::from_secs(5);

        // Unaddressed album -> silently dropped.
        pending_albums.insert(
            (-1001, None, 42, "unaddressed".into()),
            PendingAlbum {
                first: old,
                last: old,
                first_message_id: 10,
                addressed_message_id: None,
                members: vec![AlbumMember {
                    media_group_id: "unaddressed".into(),
                    addressed: false,
                    sender: "@alice".into(),
                    caption: String::new(),
                    quoted_reply: None,
                    photo: Some(vendetta_chat_router::RemotePhoto {
                        id: "p0".into(),
                        unique_id: "u0".into(),
                        size: None,
                    }),
                    document: None,
                    reply_photo: None,
                    reply_document: None,
                    reply_caption: None,
                }],
            },
        );

        // Addressed 2-photo album -> flushed as one ActionJob::DeliverPrompt.
        pending_albums.insert(
            (-1001, Some(77), 42, "addressed".into()),
            PendingAlbum {
                first: old,
                last: old,
                first_message_id: 20,
                addressed_message_id: Some(20),
                members: vec![
                    AlbumMember {
                        media_group_id: "addressed".into(),
                        addressed: true,
                        sender: "@alice".into(),
                        caption: "check both".into(),
                        quoted_reply: None,
                        photo: Some(vendetta_chat_router::RemotePhoto {
                            id: "p1".into(),
                            unique_id: "u1".into(),
                            size: None,
                        }),
                        document: None,
                        reply_photo: None,
                        reply_document: None,
                        reply_caption: None,
                    },
                    AlbumMember {
                        media_group_id: "addressed".into(),
                        addressed: false,
                        sender: "@alice".into(),
                        caption: String::new(),
                        quoted_reply: None,
                        photo: Some(vendetta_chat_router::RemotePhoto {
                            id: "p2".into(),
                            unique_id: "u2".into(),
                            size: None,
                        }),
                        document: None,
                        reply_photo: None,
                        reply_document: None,
                        reply_caption: None,
                    },
                ],
            },
        );

        let mut in_flight = HashSet::new();
        let mut active_turns = HashMap::new();
        let mut outbound_queue = VecDeque::new();
        let (action_tx, action_rx) = mpsc::channel();

        flush_pending_albums(
            &NullWorker,
            &bot,
            &settings,
            &resolved,
            &cursors,
            &mut pending_albums,
            &mut in_flight,
            &mut active_turns,
            &mut Waiting::default(),
            &mut outbound_queue,
            &action_tx,
            ALBUM_QUIET,
            ALBUM_DEADLINE,
            now,
        );

        assert!(pending_albums.is_empty());
        let job = action_rx.try_recv().expect("expected one album job");
        assert!(action_rx.try_recv().is_err());
        match job {
            ActionJob::DeliverPrompt {
                thread_id,
                message_id,
                prompt_text,
                media,
                ..
            } => {
                assert_eq!(thread_id, Some(77));
                assert_eq!(message_id, 20);
                assert_eq!(prompt_text, "[Telegram @alice]: check both");
                assert_eq!(media.photos.len(), 2);
                assert_eq!(media.photos[0].id, "p1");
                assert_eq!(media.photos[1].id, "p2");
            }
        }
    }

    #[test]
    fn enqueue_reply_media_handles_single_photo_album_and_documents() {
        const TEST_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0xfc, 0xff, 0x1f, 0x00, 0x03, 0x03, 0x02, 0x00, 0xee, 0xa3, 0x45, 0x99,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let dir = tempfile::tempdir().unwrap();
        let img1 = dir.path().join("a.png");
        let img2 = dir.path().join("b.png");
        let pdf = dir.path().join("report.pdf");
        let docx = dir.path().join("brief.docx");
        let mp4 = dir.path().join("clip.mp4");
        let mp3 = dir.path().join("voice.mp3");
        std::fs::write(&img1, TEST_PNG).unwrap();
        std::fs::write(&img2, TEST_PNG).unwrap();
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        std::fs::write(&docx, b"PK\x03\x04").unwrap();
        std::fs::write(&mp4, b"\x00\x00\x00\x18ftypmp42").unwrap();
        std::fs::write(&mp3, b"ID3\x03\x00").unwrap();

        // Single image + video + audio + PDF + DOCX -> Photo + Video + Audio + 2 Documents
        // (Documents use absolute paths per vendetta_media::video::media_reference_path rules.)
        let mut queue = VecDeque::new();
        let body = format!(
            "Here:\n![one](a.png)\n[Clip](clip.mp4)\n[Track](voice.mp3)\n[Report]({})\n[Brief]({})",
            pdf.display(),
            docx.display()
        );
        assert!(enqueue_reply_media(
            &mut queue,
            -1001,
            Some(77),
            Some(55),
            &body,
            dir.path(),
            false,
        ));
        assert_eq!(queue.len(), 5);
        assert!(matches!(queue[0].payload, OutboundPayload::Photo(_)));
        assert_eq!(queue[0].thread_id, Some(77));
        assert_eq!(queue[0].reply_to_message_id, Some(55));
        assert!(matches!(queue[1].payload, OutboundPayload::Video { .. }));
        assert!(matches!(queue[2].payload, OutboundPayload::Audio { .. }));
        assert!(matches!(queue[3].payload, OutboundPayload::Document { .. }));
        assert!(matches!(queue[4].payload, OutboundPayload::Document { .. }));

        // Two images -> MediaGroup
        let mut queue2 = VecDeque::new();
        let body2 = "![one](a.png)\n![two](b.png)";
        assert!(enqueue_reply_media(
            &mut queue2,
            -1001,
            Some(77),
            Some(55),
            body2,
            dir.path(),
            false,
        ));
        assert_eq!(queue2.len(), 1);
        match &queue2[0].payload {
            OutboundPayload::MediaGroup(imgs) => assert_eq!(imgs.len(), 2),
            _ => panic!("expected MediaGroup"),
        }

        // Sandboxed agent -> never reads host files, sends short notice instead.
        let mut sandbox_queue = VecDeque::new();
        assert!(enqueue_reply_media(
            &mut sandbox_queue,
            -1001,
            Some(77),
            Some(55),
            &body,
            dir.path(),
            true,
        ));
        assert_eq!(sandbox_queue.len(), 1);
        match &sandbox_queue[0].payload {
            OutboundPayload::Chunk(chunk) => {
                assert_eq!(
                    chunk.text,
                    "Linked files stay in the project sandbox and were not attached."
                );
            }
            _ => panic!("expected Chunk notice for sandboxed agent"),
        }
        let mut sandbox_plain = VecDeque::new();
        assert!(!enqueue_reply_media(
            &mut sandbox_plain,
            -1001,
            Some(77),
            Some(55),
            "plain text without links",
            dir.path(),
            true,
        ));
        assert!(sandbox_plain.is_empty());
    }

    #[test]
    fn prompt_to_exited_agent_waits_for_ready_shows_typing_and_delivers() {
        let harness = TestHarness::start(
            MockControlState {
                agents: Vec::new(),
                history: vec![sample_history_entry()],
                // Resumed agent starts in `unknown` state before becoming `input` ready.
                resume_into_agent: Some(sample_agent("unknown", false)),
                scripted_agent_polls: VecDeque::from([
                    vec![sample_agent("unknown", false)],
                    vec![sample_agent("unknown", false)],
                    vec![sample_agent("input", false)],
                ]),
                append_reply_on_prompt: Some(
                    json!({"id": "m-resumed", "text": "resumed and delivered", "schedule_run": null}),
                ),
                messages: vec![json!({"id": "old-0", "text": "old", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 71,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot please resume",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        let chat_actions = harness.bot_state.lock().chat_actions.clone();
        let prompts = harness.ctrl_state.lock().prompts.clone();
        let resume_calls = harness.ctrl_state.lock().resume_calls;
        harness.finish();

        assert_eq!(resume_calls, 1);
        assert_eq!(prompts.len(), 1);
        assert!(
            chat_actions
                .iter()
                .any(|a| a["chat_id"] == -1001 && a["action"] == "typing"),
            "typing action must be sent while waiting for resumed agent: {chat_actions:?}"
        );
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], "resumed and delivered");
        assert_eq!(sent[0]["reply_to_message_id"], 71);
    }

    #[test]
    fn transient_unknown_state_after_resume_retries_and_delivers() {
        let harness = TestHarness::start(
            MockControlState {
                agents: Vec::new(),
                history: vec![sample_history_entry()],
                resume_into_agent: Some(sample_agent("input", false)),
                // First plugin_prompt hits a transient unknown_state race; retry succeeds.
                reject_prompt_reason: Some("unknown_state".into()),
                append_reply_on_prompt: Some(
                    json!({"id": "m-retry", "text": "delivered after retry", "schedule_run": null}),
                ),
                messages: vec![json!({"id": "old-0", "text": "old", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 72,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot retry race",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        let prompts = harness.ctrl_state.lock().prompts.clone();
        harness.finish();

        assert_eq!(
            prompts.len(),
            2,
            "transient unknown_state after resume must be retried"
        );
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], "delivered after retry");
    }

    #[test]
    fn resumed_agent_approval_pending_holds_prompt_until_approved() {
        let harness = TestHarness::start(
            MockControlState {
                agents: Vec::new(),
                history: vec![sample_history_entry()],
                resume_into_agent: Some(sample_agent("approval", false)),
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 73,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot blocked",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 73 && r["reaction"][0]["emoji"] == "👀")
        {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            harness.ctrl_state.lock().prompts.is_empty(),
            "approval-pending resumed agent must not receive PluginPrompt"
        );

        // Approved: the waiting message goes.
        harness.ctrl_state.lock().agents = vec![sample_agent("input", false)];
        harness.emit_event(1, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && harness.ctrl_state.lock().prompts.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        let prompts = harness.ctrl_state.lock().prompts.clone();
        harness.finish();

        assert_eq!(prompts.len(), 1);
        assert!(sent.is_empty(), "the group is told nothing: {sent:?}");
    }

    #[test]
    fn enqueue_reply_media_posts_note_when_linked_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let missing_img = dir.path().join("delivered-m3h-cover.jpg");
        let missing_doc = dir.path().join("report.pdf");
        let body = format!(
            "Here is the cover ![cover]({}) and [report]({}).",
            missing_img.display(),
            missing_doc.display()
        );
        let mut queue = VecDeque::new();
        assert!(enqueue_reply_media(
            &mut queue,
            -1001,
            Some(77),
            Some(55),
            &body,
            dir.path(),
            false,
        ));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].chat_id, -1001);
        assert_eq!(queue[0].thread_id, Some(77));
        assert_eq!(queue[0].reply_to_message_id, Some(55));
        match &queue[0].payload {
            OutboundPayload::Chunk(chunk) => {
                assert_eq!(
                    chunk.text,
                    "Couldn't attach delivered-m3h-cover.jpg: file not found\nCouldn't attach report.pdf: file not found"
                );
            }
            _ => panic!("expected Chunk note for missing reply attachments"),
        }
    }

    #[test]
    fn non_group_turn_then_group_turn_with_late_transcript_after_idle_delivers_reply() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState::default(),
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        // 1. Another agent prompts the bound agent directly and the agent replies.
        let polls_before_direct = harness.ctrl_state.lock().list_agents_calls;
        harness.ctrl_state.lock().agents = vec![sample_agent("running", false)];
        harness.emit_event(1, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().list_agents_calls == polls_before_direct
        {
            thread::sleep(Duration::from_millis(15));
        }

        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("input", false)];
            c.messages.push(json!({
                "id": "m-direct",
                "text": "non-group direct reply",
                "schedule_run": null
            }));
        }
        harness.emit_event(2, Event::Agents);
        harness.emit_event(
            3,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor < 2 {
            thread::sleep(Duration::from_millis(15));
        }
        assert!(harness.bot_state.lock().sent_messages.is_empty());

        // 2. Group member prompts the bound agent; agent accepts and starts running.
        harness.bot_state.lock().updates.push(json!({
            "update_id": 1,
            "message": {
                "message_id": 80,
                "from": {"id": 42, "is_bot": false, "username": "alice"},
                "chat": {"id": -1001, "type": "supergroup"},
                "date": 1700000002,
                "text": "@grp_bot добави го към запитванията",
                "entities": [{"type": "mention", "offset": 0, "length": 8}]
            }
        }));
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 80 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }

        // Agent runs, then transitions to `input` BEFORE its transcript flushes the reply.
        let polls_before_running = harness.ctrl_state.lock().list_agents_calls;
        harness.ctrl_state.lock().agents = vec![sample_agent("running", false)];
        harness.emit_event(4, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().list_agents_calls == polls_before_running
        {
            thread::sleep(Duration::from_millis(15));
        }

        let polls_before_idle = harness.ctrl_state.lock().list_agents_calls;
        harness.ctrl_state.lock().agents = vec![sample_agent("input", false)];
        harness.emit_event(5, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().list_agents_calls == polls_before_idle
        {
            thread::sleep(Duration::from_millis(15));
        }

        // 3. Late Event::Transcript arrives with the group reply after State::Input was already seen.
        harness.ctrl_state.lock().messages.push(json!({
            "id": "m-group",
            "text": "Добавено е към запитванията.",
            "schedule_run": null
        }));
        harness.emit_event(
            6,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["text"], "Добавено е към запитванията.");
        assert_eq!(sent[0]["reply_to_message_id"], 80);
    }

    #[test]
    fn service_post_sends_markdown_and_local_files_to_bound_group_and_topic() {
        let tmp_files = tempfile::tempdir().unwrap();
        let img_path = tmp_files.path().join("chart.png");
        let doc_path = tmp_files.path().join("summary.pdf");
        const TEST_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0xfc, 0xff, 0x1f, 0x00, 0x03, 0x03, 0x02, 0x00, 0xee, 0xa3, 0x45, 0x99,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        std::fs::write(&img_path, TEST_PNG).unwrap();
        std::fs::write(&doc_path, b"%PDF-1.4 test\n").unwrap();

        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                ..Default::default()
            },
            MockBotState::default(),
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let registered = harness.ctrl_state.lock().registered_services.clone();
        assert!(
            registered.is_some(),
            "plugin must register telegram-group service"
        );
        let services = &registered.unwrap()["services"];
        assert_eq!(services[0]["name"], "telegram-group");
        assert_eq!(services[0]["methods"][0]["name"], "post");
        assert_eq!(services[0]["methods"][0]["callers"], json!(["any"]));

        harness.ctrl_state.lock().pending_service_calls.insert(
            77,
            json!({
                "call": 77,
                "service": "telegram-group",
                "method": "post",
                "args": {
                    "chat": -1001,
                    "topic": 555,
                    "text": "**Update:** deployed",
                    "files": [img_path, doc_path]
                },
                "caller": {"kind": "any"},
                "deadline_ms": 9999999999999u64
            }),
        );
        harness.emit_event(
            1,
            Event::ServiceCall {
                call: 77,
                service: PLUGIN.into(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().service_replies.is_empty() {
            thread::sleep(Duration::from_millis(15));
        }

        let replies = harness.ctrl_state.lock().service_replies.clone();
        let sent_msgs = harness.bot_state.lock().sent_messages.clone();
        let sent_photos = harness.bot_state.lock().sent_photos.clone();
        let sent_docs = harness.bot_state.lock().sent_documents.clone();
        harness.finish();

        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0]["call"], 77);
        assert_eq!(replies[0]["result"]["ok"], true);
        assert_eq!(replies[0]["result"]["chat"], -1001);
        assert_eq!(replies[0]["result"]["topic"], 555);
        assert_eq!(replies[0]["result"]["sent"], 3);

        assert_eq!(sent_msgs.len(), 1);
        assert_eq!(sent_msgs[0]["chat_id"], -1001);
        assert_eq!(sent_msgs[0]["message_thread_id"], 555);
        assert_eq!(sent_msgs[0]["text"], "Update: deployed");

        assert_eq!(sent_photos.len(), 1);
        assert!(sent_photos[0].contains("-1001"));
        assert!(sent_photos[0].contains("555"));

        assert_eq!(sent_docs.len(), 1);
        assert!(sent_docs[0].contains("-1001"));
        assert!(sent_docs[0].contains("555"));
        assert!(sent_docs[0].contains("summary.pdf"));
    }

    #[test]
    fn service_post_rejects_unbound_chat_and_missing_files() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                ..Default::default()
            },
            MockBotState::default(),
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        harness.ctrl_state.lock().pending_service_calls.insert(
            81,
            json!({
                "call": 81,
                "service": "telegram-group",
                "method": "post",
                "args": {"chat": -9999, "text": "hello"},
                "caller": {"kind": "any"},
                "deadline_ms": 9999999999999u64
            }),
        );
        harness.ctrl_state.lock().pending_service_calls.insert(
            82,
            json!({
                "call": 82,
                "service": "telegram-group",
                "method": "post",
                "args": {"chat": -1001, "files": ["/tmp/definitely-missing-vendetta-file.txt"]},
                "caller": {"kind": "any"},
                "deadline_ms": 9999999999999u64
            }),
        );
        harness.emit_event(
            1,
            Event::ServiceCall {
                call: 81,
                service: PLUGIN.into(),
            },
        );
        harness.emit_event(
            2,
            Event::ServiceCall {
                call: 82,
                service: PLUGIN.into(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().service_replies.len() < 2 {
            thread::sleep(Duration::from_millis(15));
        }

        let replies = harness.ctrl_state.lock().service_replies.clone();
        let sent_msgs = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert_eq!(replies.len(), 2);
        assert!(
            replies[0]["error"]
                .as_str()
                .is_some_and(|e| e.contains("not a bound Telegram group")),
            "expected unbound chat error: {:?}",
            replies[0]
        );
        assert!(
            replies[1]["error"]
                .as_str()
                .is_some_and(|e| e.contains("read file")),
            "expected missing file error: {:?}",
            replies[1]
        );
        assert!(sent_msgs.is_empty());
    }

    #[test]
    fn new_busy_turn_during_finishing_grace_retires_group_turn_and_does_not_leak() {
        let harness = TestHarness::start(
            MockControlState {
                agents: vec![sample_agent("input", false)],
                messages: vec![json!({"id": "m0", "text": "preexisting", "schedule_run": null})],
                ..Default::default()
            },
            MockBotState {
                updates: vec![json!({
                    "update_id": 1,
                    "message": {
                        "message_id": 90,
                        "from": {"id": 42, "is_bot": false, "username": "alice"},
                        "chat": {"id": -1001, "type": "supergroup"},
                        "date": 1700000001,
                        "text": "@grp_bot run silent task",
                        "entities": [{"type": "mention", "offset": 0, "length": 8}]
                    }
                })],
                ..Default::default()
            },
            json!({
                "token": {"env": "UNUSED"},
                "allowed_user_ids": [42],
                "groups": [{"chat_id": -1001, "title": "^backend-api$"}]
            }),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && !harness
                .bot_state
                .lock()
                .reactions
                .iter()
                .any(|r| r["message_id"] == 90 && r["reaction"][0]["emoji"] == "👍")
        {
            thread::sleep(Duration::from_millis(15));
        }

        // Group turn runs (`Running`), then finishes (`Input`) with no reply yet (enters FINISHING_TURN_GRACE).
        seen_running(&harness, 1);

        let polls_before_idle = harness.ctrl_state.lock().list_agents_calls;
        harness.ctrl_state.lock().agents = vec![sample_agent("input", false)];
        harness.emit_event(2, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().list_agents_calls == polls_before_idle
        {
            thread::sleep(Duration::from_millis(15));
        }

        // Within FINISHING_TURN_GRACE, a new busy turn (owner's private prompt) starts.
        // The group turn must retire at once rather than staying alive for the new turn's reply.
        let polls_before_owner_running = harness.ctrl_state.lock().list_agents_calls;
        harness.ctrl_state.lock().agents = vec![sample_agent("running", false)];
        harness.emit_event(3, Event::Agents);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline
            && harness.ctrl_state.lock().list_agents_calls == polls_before_owner_running
        {
            thread::sleep(Duration::from_millis(15));
        }

        {
            let mut c = harness.ctrl_state.lock();
            c.agents = vec![sample_agent("input", false)];
            c.messages.push(json!({
                "id": "m-owner-private",
                "text": "owner private reply",
                "schedule_run": null
            }));
        }
        harness.emit_event(4, Event::Agents);
        harness.emit_event(
            5,
            Event::Transcript {
                process_key: "proc-1".into(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && harness.ctrl_state.lock().cursor < 2 {
            thread::sleep(Duration::from_millis(15));
        }

        let sent = harness.bot_state.lock().sent_messages.clone();
        harness.finish();

        assert!(
            !sent.iter().any(|m| {
                m["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("owner private reply"))
            }),
            "new busy turn during FINISHING_TURN_GRACE must not leak to group: {sent:?}"
        );
    }
}
