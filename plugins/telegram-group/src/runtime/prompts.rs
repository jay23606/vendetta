//! Group prompt queuing, album flushing, and busy-agent waiting management.

use super::{
    ActionJob, AlbumKey, GroupTurn, PendingAlbum, PendingSend, WorkerClient,
    find_binding_with_status, outbound::enqueue_plain, turns::agent_is_busy_or_waiting,
};
use crate::{
    config::{GroupBinding, Settings},
    resolve::{BindingStatus, ResolvedBindings, TargetAgent},
    state::Listed,
    telegram_io::{InboundMedia, format_group_prompt},
};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::mpsc,
    time::{Duration, Instant},
};
use vendetta_protocol::{State, now_ms};
use vendetta_telegram_bot::api::BotClient;

/// A member's message waiting for its agent, kept in memory only: prompts are never persisted,
/// so a restart drops what still waits.
#[derive(Clone, Debug)]
pub(super) struct GroupPrompt {
    pub(super) chat_id: i64,
    pub(super) thread_id: Option<i64>,
    pub(super) message_id: i64,
    pub(super) text: String,
    pub(super) media: InboundMedia,
    /// How often the worker refused it although the agent was listed ready.
    pub(super) refusals: u8,
}

/// Members' messages waiting per group while its agent is busy, and each one handed to the
/// actions thread until its outcome comes back, so a refusal puts it back in line.
#[derive(Default)]
pub(super) struct Waiting {
    pub(super) queues: HashMap<i64, VecDeque<GroupPrompt>>,
    pub(super) sent: HashMap<String, GroupPrompt>,
    /// Groups whose agent refused a message although listed ready: theirs wait for a fresh list.
    pub(super) held: HashSet<i64>,
}

const MAX_WAITING_PER_GROUP: usize = 20;
pub(super) const MAX_REFUSALS: u8 = 3;
const OWNER_NOTE_TIMEOUT: Duration = Duration::from_secs(2);

/// Tells the owner, never the group, about what kept a member's message from its agent: an alert
/// in the agent's chat when one is known, else the root chat.
pub(super) fn tell_owner(feed: &dyn WorkerClient, agent: Option<&str>, note: &str) {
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
pub(super) fn binding_busy(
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
pub(super) fn submit_group_prompt(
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
pub(super) fn release_waiting(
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
pub(super) fn flush_pending_albums(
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
