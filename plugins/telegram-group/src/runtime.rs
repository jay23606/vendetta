//! Runtime event loop for `vendetta-telegram-group`.
//!
//! Uses two control-socket connections (`feed` for subscriptions and reads,
//! `actions` for `resume_agent` and `plugin_prompt`), a background Telegram
//! `getUpdates` poller thread, a 120s `Heartbeat`, and `watch_termination`.

use crate::{
    PLUGIN,
    config::{GroupBinding, Settings, validate},
    resolve::{Resolution, TargetAgent, resolve_binding},
    state::StateStore,
    telegram_io::{
        BotMessageTracker, InboundAction, decode_update, get_updates_long_poll,
        send_markdown_reply, send_plain_reply,
    },
    ui::{UiContext, UiManager},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use vendetta_protocol::{
    AgentInfo, Client, Event, Heartbeat, State, Topic,
    rpc::{
        agents::{HistoryListing, ListAgents, ListHistory},
        conversation::{ReadAgentMessages, ReadFinal},
        launch::ResumeAgent,
        plugins::PluginPrompt,
    },
    terminating, uncertain,
};
use vendetta_telegram_bot::api::{BotClient, BotIdentity};
use vendetta_ui_common::plugin::{config_flag, plugin_table};

const HEARTBEAT_LIMIT: Duration = Duration::from_secs(120);
const POLL_TIMEOUT_SECS: u64 = 25;
const POLL_ERROR_BACKOFF: Duration = Duration::from_secs(2);
const EVENT_WAIT: Duration = Duration::from_millis(150);
const TYPING_INTERVAL: Duration = Duration::from_secs(4);
const TURN_REPLY_TTL: Duration = Duration::from_secs(600);
const RESUME_WAIT: Duration = Duration::from_secs(10);
const RESUME_POLL: Duration = Duration::from_millis(150);
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const HISTORY_LIMIT: usize = 200;
const MAX_TRANSCRIPT_PAGES: usize = 64;

/// Runtime tuning parameters (overridable in loopback tests).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PollConfig {
    pub poll_timeout_secs: u64,
    pub event_wait: Duration,
    pub typing_interval: Duration,
}

impl Default for PollConfig {
    fn default() -> Self {
        Self {
            poll_timeout_secs: POLL_TIMEOUT_SECS,
            event_wait: EVENT_WAIT,
            typing_interval: TYPING_INTERVAL,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AttentionState {
    question_pending: bool,
    approval: bool,
}

impl AttentionState {
    fn of(agent: &AgentInfo) -> Self {
        Self {
            question_pending: agent.question_pending,
            approval: agent.state == State::Approval,
        }
    }
}

#[derive(Clone, Debug)]
struct GroupTurn {
    chat_id: i64,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    started_at: Instant,
    last_typing_at: Option<Instant>,
}

enum ActionJob {
    DeliverPrompt {
        chat_id: i64,
        thread_id: Option<i64>,
        message_id: i64,
        binding: GroupBinding,
        prompt_text: String,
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
        baseline_cursor: Option<String>,
    },
    Rejected {
        chat_id: i64,
        thread_id: Option<i64>,
        message_id: i64,
        conversation_key: String,
        reason: String,
    },
    Failed {
        chat_id: i64,
        thread_id: Option<i64>,
        message_id: i64,
        conversation_key: String,
        error: String,
    },
    Uncertain {
        chat_id: i64,
        thread_id: Option<i64>,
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
pub(crate) fn run_loop(
    settings: Settings,
    mut state: StateStore,
    bot: BotClient,
    identity: BotIdentity,
    feed: Client,
    actions: Client,
    stop: Arc<AtomicBool>,
    config: PollConfig,
) -> Result<()> {
    feed.subscribe(&[
        Topic::Agents,
        Topic::Transcripts,
        Topic::History,
        Topic::UiCalls,
        Topic::Resync,
    ])?;
    feed.call("report_health", json!({"state": "running"}))?;

    let heartbeat = Heartbeat::new("telegram-group", HEARTBEAT_LIMIT);
    let mut tracker = BotMessageTracker::default();
    let mut ui = UiManager::new();

    let mut agents = fetch_agents(&feed)?;
    let mut history = fetch_history(&feed, &settings, &state.data.ui_bindings)?;
    let mut cursors: HashMap<String, String> = HashMap::new();
    let mut attention: HashMap<String, AttentionState> = HashMap::new();
    let mut in_flight_keys: HashSet<String> = HashSet::new();
    let mut active_turns: HashMap<String, GroupTurn> = HashMap::new();

    // Baseline existing bound conversations at startup so historical messages are never replayed.
    sync_baselines(
        &feed,
        &settings,
        &state.data.ui_bindings,
        &agents,
        &history,
        &in_flight_keys,
        &mut cursors,
        &mut attention,
    );
    ui.sync_pages(
        &feed,
        &UiContext {
            bot: Some(&identity),
            bot_error: None,
            settings: &settings,
            ui_bindings: &state.data.ui_bindings,
            agents: &agents,
            history: &history,
        },
    )?;

    let (poll_tx, poll_rx) = mpsc::channel::<Vec<Value>>();
    let poll_bot = bot.clone_client()?;
    let initial_offset = state.data.last_update_id.map(|id| id.saturating_add(1));
    let poll_stop = stop.clone();
    let poll_timeout = config.poll_timeout_secs;
    thread::Builder::new()
        .name("telegram-group-poll".into())
        .spawn(move || {
            poll_updates_loop(poll_bot, initial_offset, poll_timeout, poll_tx, poll_stop);
        })
        .context("Start Telegram poll thread")?;

    let (action_tx, action_rx) = mpsc::channel::<ActionJob>();
    let (outcome_tx, outcome_rx) = mpsc::channel::<ActionOutcome>();
    let action_stop = stop.clone();
    let action_handle = thread::Builder::new()
        .name("telegram-group-actions".into())
        .spawn(move || {
            actions_worker(actions, action_rx, outcome_tx, action_stop);
        })
        .context("Start Telegram group actions thread")?;

    let result = (|| -> Result<()> {
        while !terminating() && !stop.load(Ordering::Relaxed) {
            heartbeat.beat();
            ensure!(!feed.closed(), "Control connection closed");

            // 1. Process inbound Telegram updates from the poller thread.
            while let Ok(updates) = poll_rx.try_recv() {
                for update in updates {
                    let decoded = decode_update(
                        &update,
                        &identity,
                        |chat_id| find_binding(&settings, &state.data.ui_bindings, chat_id),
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
                    let Some(binding) =
                        find_binding(&settings, &state.data.ui_bindings, inbound.chat_id).cloned()
                    else {
                        continue;
                    };
                    match inbound.action {
                        InboundAction::Help => {
                            let uname = identity.username.as_deref().unwrap_or("bot");
                            let text = format!(
                                "Mention @{uname} or reply to one of my messages to prompt the bound agent.\nCommands: /status, /help"
                            );
                            let _ = send_plain_reply(
                                &bot,
                                &mut tracker,
                                inbound.chat_id,
                                inbound.thread_id,
                                Some(inbound.message_id),
                                &text,
                            );
                        }
                        InboundAction::Status => {
                            let msg = format_status_message(&binding, &agents, &history);
                            let _ = send_plain_reply(
                                &bot,
                                &mut tracker,
                                inbound.chat_id,
                                inbound.thread_id,
                                Some(inbound.message_id),
                                &msg,
                            );
                        }
                        InboundAction::Prompt { text } => {
                            match resolve_binding(&binding, &agents, &history) {
                                Ok(Resolution::Exact(target)) => {
                                    let target_key = target.conversation_key().to_owned();
                                    let needs_resume = !target.is_live();
                                    let already_baselined = cursors.contains_key(&target_key);
                                    in_flight_keys.insert(target_key.clone());
                                    active_turns.insert(
                                        target_key.clone(),
                                        GroupTurn {
                                            chat_id: inbound.chat_id,
                                            thread_id: inbound.thread_id,
                                            reply_to_message_id: Some(inbound.message_id),
                                            started_at: Instant::now(),
                                            last_typing_at: None,
                                        },
                                    );
                                    let _ = action_tx.send(ActionJob::DeliverPrompt {
                                        chat_id: inbound.chat_id,
                                        thread_id: inbound.thread_id,
                                        message_id: inbound.message_id,
                                        binding,
                                        prompt_text: text,
                                        target_key,
                                        needs_resume,
                                        already_baselined,
                                    });
                                }
                                Ok(Resolution::None) => {
                                    let _ = bot.set_message_reaction(
                                        inbound.chat_id,
                                        inbound.message_id,
                                        "👎",
                                        false,
                                    );
                                    let _ = send_plain_reply(
                                        &bot,
                                        &mut tracker,
                                        inbound.chat_id,
                                        inbound.thread_id,
                                        Some(inbound.message_id),
                                        "No matching agent found for this group binding.",
                                    );
                                }
                                Ok(Resolution::Ambiguous(count)) => {
                                    let _ = bot.set_message_reaction(
                                        inbound.chat_id,
                                        inbound.message_id,
                                        "👎",
                                        false,
                                    );
                                    let _ = send_plain_reply(
                                        &bot,
                                        &mut tracker,
                                        inbound.chat_id,
                                        inbound.thread_id,
                                        Some(inbound.message_id),
                                        &format!(
                                            "Group binding is ambiguous ({count} matching agents); narrow the title or id."
                                        ),
                                    );
                                }
                                Err(err) => {
                                    let _ = bot.set_message_reaction(
                                        inbound.chat_id,
                                        inbound.message_id,
                                        "👎",
                                        false,
                                    );
                                    let _ = send_plain_reply(
                                        &bot,
                                        &mut tracker,
                                        inbound.chat_id,
                                        inbound.thread_id,
                                        Some(inbound.message_id),
                                        &format!("Invalid group binding: {err:#}"),
                                    );
                                }
                            }
                        }
                    }
                }
            }

            // 2. Process completed prompt/resume actions.
            while let Ok(outcome) = outcome_rx.try_recv() {
                match outcome {
                    ActionOutcome::Submitted {
                        chat_id,
                        thread_id,
                        message_id,
                        conversation_key,
                        baseline_cursor,
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        if let Some(cursor) = baseline_cursor {
                            cursors.entry(conversation_key.clone()).or_insert(cursor);
                        }
                        let _ = bot.set_message_reaction(chat_id, message_id, "👍", false);
                        let _ = bot.send_chat_action(chat_id, thread_id, "typing");
                        active_turns
                            .entry(conversation_key)
                            .and_modify(|turn| {
                                turn.last_typing_at = Some(Instant::now());
                            })
                            .or_insert_with(|| GroupTurn {
                                chat_id,
                                thread_id,
                                reply_to_message_id: Some(message_id),
                                started_at: Instant::now(),
                                last_typing_at: Some(Instant::now()),
                            });
                    }
                    ActionOutcome::Rejected {
                        chat_id,
                        thread_id,
                        message_id,
                        conversation_key,
                        reason,
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        active_turns.remove(&conversation_key);
                        let _ = bot.set_message_reaction(chat_id, message_id, "👎", false);
                        let _ = send_plain_reply(
                            &bot,
                            &mut tracker,
                            chat_id,
                            thread_id,
                            Some(message_id),
                            &format!("Agent rejected prompt: {reason}"),
                        );
                    }
                    ActionOutcome::Failed {
                        chat_id,
                        thread_id,
                        message_id,
                        conversation_key,
                        error,
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        active_turns.remove(&conversation_key);
                        let _ = bot.set_message_reaction(chat_id, message_id, "👎", false);
                        let _ = send_plain_reply(
                            &bot,
                            &mut tracker,
                            chat_id,
                            thread_id,
                            Some(message_id),
                            &format!("Failed to send prompt: {error}"),
                        );
                    }
                    ActionOutcome::Uncertain {
                        chat_id,
                        thread_id,
                        message_id,
                        conversation_key,
                    } => {
                        in_flight_keys.remove(&conversation_key);
                        active_turns.remove(&conversation_key);
                        let _ = send_plain_reply(
                            &bot,
                            &mut tracker,
                            chat_id,
                            thread_id,
                            Some(message_id),
                            "Prompt delivery to the agent is uncertain; not retrying.",
                        );
                    }
                }
            }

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
            let mut ui_calls: Vec<u64> = Vec::new();
            let mut ui_wanted: Vec<String> = Vec::new();

            for event in events {
                match event {
                    Event::Agents => refresh_agents = true,
                    Event::History => refresh_history = true,
                    Event::Transcript { process_key } => {
                        transcript_processes.insert(process_key);
                    }
                    Event::UiCall { call, plugin } if plugin == PLUGIN => {
                        ui_calls.push(call);
                    }
                    Event::UiWanted { plugin, page } if plugin == PLUGIN => {
                        ui_wanted.push(page);
                    }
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
            }
            if refresh_history {
                history = fetch_history(&feed, &settings, &state.data.ui_bindings)?;
            }

            let mut bindings_changed = false;
            for call in ui_calls {
                if ui.handle_call(&feed, call, &settings, &mut state, &agents, &history)? {
                    bindings_changed = true;
                }
            }
            if bindings_changed {
                history = fetch_history(&feed, &settings, &state.data.ui_bindings)?;
            }

            for page in ui_wanted {
                ui.handle_wanted(
                    &feed,
                    &page,
                    &settings,
                    &state.data.ui_bindings,
                    &agents,
                    &history,
                )?;
            }

            // Baseline any newly bound or newly started live conversations (excluding in-flight resumes).
            sync_baselines(
                &feed,
                &settings,
                &state.data.ui_bindings,
                &agents,
                &history,
                &in_flight_keys,
                &mut cursors,
                &mut attention,
            );

            // Notify on transitions to question_pending or State::Approval.
            if refresh_agents {
                check_attention_transitions(
                    &bot,
                    &mut tracker,
                    &settings,
                    &state.data.ui_bindings,
                    &agents,
                    &history,
                    &mut attention,
                );
            }

            // Read and deliver completed replies for bound agents whose transcript grew (or on resync).
            if resync || !transcript_processes.is_empty() {
                deliver_new_replies(
                    &feed,
                    &bot,
                    &mut tracker,
                    &settings,
                    &state.data.ui_bindings,
                    &agents,
                    &history,
                    resync,
                    &transcript_processes,
                    &mut cursors,
                    &mut active_turns,
                );
            }

            // Keep typing indicator alive while a group-triggered turn is running.
            refresh_typing(
                &bot,
                &settings,
                &state.data.ui_bindings,
                &agents,
                &history,
                &mut active_turns,
                config.typing_interval,
            );

            ui.sync_pages(
                &feed,
                &UiContext {
                    bot: Some(&identity),
                    bot_error: None,
                    settings: &settings,
                    ui_bindings: &state.data.ui_bindings,
                    agents: &agents,
                    history: &history,
                },
            )?;
        }
        Ok(())
    })();

    stop.store(true, Ordering::Release);
    drop(action_tx);
    let _ = action_handle.join();
    result
}

fn poll_updates_loop(
    bot: BotClient,
    mut next_offset: Option<i64>,
    timeout_secs: u64,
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
                if vendetta_telegram_bot::api::wait_until(
                    Instant::now() + POLL_ERROR_BACKOFF,
                    &stop,
                )
                .is_err()
                {
                    break;
                }
            }
        }
    }
}

fn actions_worker(
    actions: Client,
    rx: mpsc::Receiver<ActionJob>,
    tx: mpsc::Sender<ActionOutcome>,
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
                target_key,
                needs_resume,
                already_baselined,
            } => {
                let outcome = execute_deliver_prompt(
                    &actions,
                    chat_id,
                    thread_id,
                    message_id,
                    &binding,
                    &prompt_text,
                    &target_key,
                    needs_resume,
                    already_baselined,
                    &stop,
                );
                if tx.send(outcome).is_err() {
                    break;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_deliver_prompt(
    actions: &Client,
    chat_id: i64,
    thread_id: Option<i64>,
    message_id: i64,
    binding: &GroupBinding,
    prompt_text: &str,
    target_key: &str,
    needs_resume: bool,
    already_baselined: bool,
    stop: &AtomicBool,
) -> ActionOutcome {
    let fail = |error: String| ActionOutcome::Failed {
        chat_id,
        thread_id,
        message_id,
        conversation_key: target_key.to_owned(),
        error,
    };

    let live_agent = if needs_resume {
        let hist = match actions.request_timeout(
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
        if let Err(err) = actions.request_timeout(&ResumeAgent { id: entry.id }, RPC_TIMEOUT) {
            return fail(format!("Could not resume agent: {err:#}"));
        }
        let deadline = Instant::now() + RESUME_WAIT;
        loop {
            if stop.load(Ordering::Relaxed) || terminating() {
                return fail("Plugin is stopping".into());
            }
            match actions.request_timeout(&ListAgents {}, RPC_TIMEOUT) {
                Ok(list) => {
                    if let Some(found) = list
                        .agents
                        .into_iter()
                        .find(|a| a.conversation_key == target_key)
                    {
                        break found;
                    }
                }
                Err(err) => return fail(format!("{err:#}")),
            }
            if Instant::now() >= deadline {
                return fail("Resumed agent did not become live in time".into());
            }
            thread::sleep(RESUME_POLL);
        }
    } else {
        let list = match actions.request_timeout(&ListAgents {}, RPC_TIMEOUT) {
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
        found
    };

    let baseline_cursor = if !already_baselined {
        match actions.request_timeout(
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

    // Never retry an uncertain plugin_prompt!
    match actions.request_timeout(
        &PluginPrompt {
            id: live_agent.id,
            text: prompt_text.to_owned(),
            label: binding.label.clone(),
            require_idle: false,
        },
        RPC_TIMEOUT,
    ) {
        Ok(receipt) if receipt.submitted => ActionOutcome::Submitted {
            chat_id,
            thread_id,
            message_id,
            conversation_key: target_key.to_owned(),
            baseline_cursor,
        },
        Ok(receipt) => ActionOutcome::Rejected {
            chat_id,
            thread_id,
            message_id,
            conversation_key: target_key.to_owned(),
            reason: receipt
                .message
                .or(receipt.reason)
                .unwrap_or_else(|| "rejected".into()),
        },
        Err(err) if uncertain(&err) => ActionOutcome::Uncertain {
            chat_id,
            thread_id,
            message_id,
            conversation_key: target_key.to_owned(),
        },
        Err(err) => fail(format!("{err:#}")),
    }
}

fn all_bindings<'a>(
    settings: &'a Settings,
    ui_bindings: &'a [GroupBinding],
) -> Vec<&'a GroupBinding> {
    settings.groups.iter().chain(ui_bindings.iter()).collect()
}

fn find_binding<'a>(
    settings: &'a Settings,
    ui_bindings: &'a [GroupBinding],
    chat_id: i64,
) -> Option<&'a GroupBinding> {
    all_bindings(settings, ui_bindings)
        .into_iter()
        .find(|b| b.chat_id == chat_id)
}

fn fetch_agents(client: &Client) -> Result<Vec<AgentInfo>> {
    Ok(client.request_timeout(&ListAgents {}, RPC_TIMEOUT)?.agents)
}

fn fetch_history(
    client: &Client,
    settings: &Settings,
    ui_bindings: &[GroupBinding],
) -> Result<Vec<HistoryListing>> {
    let mut entries = client
        .request_timeout(
            &ListHistory {
                limit: Some(HISTORY_LIMIT),
                conversation_key: None,
                conversation_keys: Vec::new(),
            },
            RPC_TIMEOUT,
        )?
        .entries;

    let mut seen: HashSet<String> = entries.iter().map(|e| e.conversation_key.clone()).collect();
    let missing_keys: Vec<String> = all_bindings(settings, ui_bindings)
        .into_iter()
        .filter(|b| b.auto_resume)
        .filter_map(|b| b.id.as_deref())
        .filter(|id| id.starts_with("vendetta:") && !seen.contains(*id))
        .map(str::to_owned)
        .collect();

    if !missing_keys.is_empty() {
        let extra = client
            .request_timeout(
                &ListHistory {
                    limit: None,
                    conversation_key: None,
                    conversation_keys: missing_keys,
                },
                RPC_TIMEOUT,
            )?
            .entries;
        for entry in extra {
            if seen.insert(entry.conversation_key.clone()) {
                entries.push(entry);
            }
        }
    }
    Ok(entries)
}

#[allow(clippy::too_many_arguments)]
fn sync_baselines(
    feed: &Client,
    settings: &Settings,
    ui_bindings: &[GroupBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
    in_flight_keys: &HashSet<String>,
    cursors: &mut HashMap<String, String>,
    attention: &mut HashMap<String, AttentionState>,
) {
    for binding in all_bindings(settings, ui_bindings) {
        let Ok(Resolution::Exact(TargetAgent::Live(agent))) =
            resolve_binding(binding, agents, history)
        else {
            continue;
        };
        let key = &agent.conversation_key;
        if key.is_empty() {
            continue;
        }
        attention
            .entry(key.clone())
            .or_insert_with(|| AttentionState::of(&agent));
        if !cursors.contains_key(key) && !in_flight_keys.contains(key) {
            match feed.request_timeout(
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

fn check_attention_transitions(
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    settings: &Settings,
    ui_bindings: &[GroupBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
    attention: &mut HashMap<String, AttentionState>,
) {
    // Group bound chats by conversation_key to send each notice once per bound chat.
    let mut notices: Vec<(i64, &'static str)> = Vec::new();
    let mut updated: HashMap<String, AttentionState> = HashMap::new();

    for binding in all_bindings(settings, ui_bindings) {
        let Ok(Resolution::Exact(TargetAgent::Live(agent))) =
            resolve_binding(binding, agents, history)
        else {
            continue;
        };
        let key = &agent.conversation_key;
        if key.is_empty() {
            continue;
        }
        let now = AttentionState::of(&agent);
        let prev = attention.get(key).copied().unwrap_or(now);
        updated.insert(key.clone(), now);

        let became_question = !prev.question_pending && now.question_pending;
        let became_approval = !prev.approval && now.approval;
        let notice = match (became_question, became_approval) {
            (true, true) => Some("Agent is waiting for owner input/approval in Vendetta."),
            (true, false) => Some("Agent is waiting for owner input in Vendetta."),
            (false, true) => Some("Agent is waiting for owner approval in Vendetta."),
            (false, false) => None,
        };
        if let Some(msg) = notice {
            notices.push((binding.chat_id, msg));
        }
    }

    for (key, state) in updated {
        attention.insert(key, state);
    }

    for (chat_id, msg) in notices {
        let _ = send_plain_reply(bot, tracker, chat_id, None, None, msg);
    }
}

#[allow(clippy::too_many_arguments)]
fn deliver_new_replies(
    feed: &Client,
    bot: &BotClient,
    tracker: &mut BotMessageTracker,
    settings: &Settings,
    ui_bindings: &[GroupBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
    resync: bool,
    transcript_processes: &HashSet<String>,
    cursors: &mut HashMap<String, String>,
    active_turns: &mut HashMap<String, GroupTurn>,
) {
    // Map conversation_key -> (AgentInfo, Vec<chat_id>) for matched bindings.
    let mut targets: HashMap<String, (AgentInfo, Vec<i64>)> = HashMap::new();
    for binding in all_bindings(settings, ui_bindings) {
        let Ok(Resolution::Exact(TargetAgent::Live(agent))) =
            resolve_binding(binding, agents, history)
        else {
            continue;
        };
        if !resync && !transcript_processes.contains(&agent.process_key) {
            continue;
        }
        let key = agent.conversation_key.clone();
        if key.is_empty() {
            continue;
        }
        targets
            .entry(key)
            .and_modify(|(_, chats)| chats.push(binding.chat_id))
            .or_insert_with(|| (*agent, vec![binding.chat_id]));
    }

    for (key, (agent, chats)) in targets {
        let Some(mut cursor) = cursors.get(&key).cloned() else {
            continue;
        };
        let mut collected = Vec::new();
        for _ in 0..MAX_TRANSCRIPT_PAGES {
            let resp = match feed.request_timeout(
                &ReadAgentMessages {
                    id: agent.id.clone(),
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
                break;
            }
            collected.extend(resp.messages);
            if !resp.has_more {
                break;
            }
        }
        cursors.insert(key.clone(), cursor);

        if collected.is_empty() {
            continue;
        }

        for msg in collected {
            let mut body = msg.text;
            if body.trim().is_empty()
                && let Some(reference) = msg.final_reference
                && let Ok(full) = feed.request_timeout(&ReadFinal { reference }, RPC_TIMEOUT)
            {
                body = full.text;
            }
            if body.trim().is_empty() {
                continue;
            }
            for &chat_id in &chats {
                let (thread_id, reply_to) = match active_turns.get(&key) {
                    Some(turn) if turn.chat_id == chat_id => {
                        (turn.thread_id, turn.reply_to_message_id)
                    }
                    _ => (None, None),
                };
                if let Err(err) =
                    send_markdown_reply(bot, tracker, chat_id, thread_id, reply_to, &body)
                {
                    eprintln!("vendetta-telegram-group: sendMessage failed: {err:#}");
                }
            }
            if let Some(turn) = active_turns.get_mut(&key) {
                turn.reply_to_message_id = None;
            }
        }
        active_turns.remove(&key);
    }
}

fn refresh_typing(
    bot: &BotClient,
    settings: &Settings,
    ui_bindings: &[GroupBinding],
    agents: &[AgentInfo],
    history: &[HistoryListing],
    active_turns: &mut HashMap<String, GroupTurn>,
    typing_interval: Duration,
) {
    let now = Instant::now();
    active_turns.retain(|_, turn| now.saturating_duration_since(turn.started_at) < TURN_REPLY_TTL);
    if active_turns.is_empty() {
        return;
    }

    let mut live_running: HashSet<String> = HashSet::new();
    for binding in all_bindings(settings, ui_bindings) {
        if let Ok(Resolution::Exact(TargetAgent::Live(agent))) =
            resolve_binding(binding, agents, history)
            && agent.state == State::Running
        {
            live_running.insert(agent.conversation_key.clone());
        }
    }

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

fn format_status_message(
    binding: &GroupBinding,
    agents: &[AgentInfo],
    history: &[HistoryListing],
) -> String {
    match resolve_binding(binding, agents, history) {
        Ok(Resolution::Exact(target)) => {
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
        Ok(Resolution::None) => "No matching agent found for this group binding.".to_owned(),
        Ok(Resolution::Ambiguous(n)) => {
            format!("Binding is ambiguous ({n} matching agents); narrow the title or id.")
        }
        Err(err) => format!("Invalid group binding: {err:#}"),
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
        reactions: Vec<Value>,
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
                                let payload: Value = serde_json::from_slice(
                                    &buf[hdr_end + 4..hdr_end + 4 + content_len],
                                )
                                .unwrap_or(Value::Null);
                                let result = {
                                    let mut guard = state.lock();
                                    match method {
                                        "getMe" => {
                                            json!({"id": 999, "is_bot": true, "username": "grp_bot"})
                                        }
                                        "getUpdates" => {
                                            let offset = payload["offset"].as_i64().unwrap_or(0);
                                            let batch: Vec<Value> = guard
                                                .updates
                                                .iter()
                                                .filter(|u| {
                                                    u["update_id"].as_i64().unwrap_or(0) >= offset
                                                })
                                                .cloned()
                                                .collect();
                                            json!(batch)
                                        }
                                        "sendMessage" => {
                                            let id = 800 + guard.sent_messages.len() as i64;
                                            guard.sent_messages.push(payload.clone());
                                            json!({"message_id": id, "chat": {"id": payload["chat_id"]}})
                                        }
                                        "setMessageReaction" => {
                                            guard.reactions.push(payload);
                                            json!(true)
                                        }
                                        "sendChatAction" => json!(true),
                                        _ => json!(true),
                                    }
                                };
                                let body = json!({"ok": true, "result": result}).to_string();
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
        messages: Vec<Value>,
        cursor: usize,
        prompts: Vec<Value>,
        fail_prompt_uncertain: bool,
        contributions_published: bool,
        feed_writer: Option<std::os::unix::net::UnixStream>,
    }

    fn start_mock_control(sock_path: &std::path::Path, state: Arc<Mutex<MockControlState>>) {
        let listener = UnixListener::bind(sock_path).unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let state = state.clone();
                thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut writer = stream;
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
                                state.lock().feed_writer = Some(writer.try_clone().unwrap());
                                Ok(json!({}))
                            }
                            "report_health" | "ui_set_page" => Ok(json!({})),
                            "ui_set_contributions" => {
                                state.lock().contributions_published = true;
                                Ok(json!({}))
                            }
                            "list_agents" => Ok(json!({"agents": state.lock().agents.clone()})),
                            "list_history" => Ok(json!({"entries": []})),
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
                                    Ok(json!({
                                        "id": params["id"],
                                        "cursor": guard.cursor.to_string(),
                                        "messages": msgs,
                                        "supported": true,
                                        "has_more": false,
                                        "reset": false,
                                        "untrusted": true,
                                        "local_root": null
                                    }))
                                }
                            }
                            "plugin_prompt" => {
                                let mut guard = state.lock();
                                guard.prompts.push(params.clone());
                                if guard.fail_prompt_uncertain {
                                    // Drop connection immediately to simulate uncertain delivery!
                                    drop(writer);
                                    return;
                                }
                                Ok(json!({"id": params["id"], "submitted": true}))
                            }
                            _ => Ok(json!({})),
                        };
                        if write_frame(&mut writer, &Frame::response(id, reply, "too_large"))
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
                },
            )
        });

        // Wait for startup baseline and initial UI publish, then confirm no historical message replayed.
        let baseline_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < baseline_deadline && !ctrl_state.lock().contributions_published {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ctrl_state.lock().contributions_published);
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

        // Push a new completed agent message and Transcript event.
        {
            let mut c = ctrl_state.lock();
            c.messages
                .push(json!({"id": "m2", "text": "**All tests passed**", "schedule_run": null}));
            if let Some(writer) = c.feed_writer.as_mut() {
                let _ = write_frame(
                    writer,
                    &Frame::Event {
                        seq: 1,
                        event: Event::Transcript {
                            process_key: "proc-1".into(),
                        },
                    },
                );
            }
        }

        // Push Agents transition to question_pending = true.
        {
            let mut c = ctrl_state.lock();
            c.agents = vec![sample_agent("input", true)];
            if let Some(writer) = c.feed_writer.as_mut() {
                let _ = write_frame(
                    writer,
                    &Frame::Event {
                        seq: 2,
                        event: Event::Agents,
                    },
                );
            }
        }

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && bot_state.lock().sent_messages.len() < 3 {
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
        assert!(
            sent.iter()
                .any(|m| m["text"] == "Agent is waiting for owner input in Vendetta.")
        );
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
                },
            )
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && bot_state.lock().sent_messages.is_empty() {
            thread::sleep(Duration::from_millis(20));
        }

        stop.store(true, Ordering::Release);
        handle.join().unwrap().unwrap();

        // Exactly 1 plugin_prompt attempt, never retried.
        assert_eq!(ctrl_state.lock().prompts.len(), 1);
        assert!(bot_state.lock().sent_messages.iter().any(|m| {
            m["text"]
                .as_str()
                .is_some_and(|t| t.contains("uncertain") && t.contains("not retrying"))
        }));
    }
}
