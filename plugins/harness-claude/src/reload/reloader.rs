//! Claude sessions kept in step with the folder a target registered.
//!
//! Claude reads a plugin's skills and MCP servers when a session starts or
//! its plugins reload. When `tools_reload` brings a target's skills digest or
//! gateway that differs from the last applied (a tool change needs none: the
//! gateway tells sessions by `list_changed`), each live session reloads its plugins
//! once idle (`/reload-plugins --force`: the conversation stays, the next
//! message is not cached), never one working, asking, or awaiting approval.
//! A reload is confirmed by the Mod registering again, as a plugin reload
//! restarts it; then its chat gets a one-line note. A session the reload
//! cannot reach (no Mod connection, or the reload is refused or never
//! confirmed) gets one note to restart the conversation instead, once, never
//! again and never after a reload.
//!
//! What is kept across a restart of this plugin (`shared-reload.json` in its
//! state folder): the skills digest and gateway last applied per target, and which sessions
//! reloaded or were told, by process key. Never a prompt. The folder itself
//! is never read: its digest and gateway are all the call carries.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};

/// How long a dispatched reload has to show the Mod registering again.
pub const CONFIRM: Duration = Duration::from_secs(30);
/// An idle session is reloaded once it has stayed idle this long;
/// `VENDETTA_TEST_SHARED_SETTLED_MS` in a test.
pub const SETTLED: Duration = Duration::from_secs(3);
const NOTES: usize = 64;
/// Refusals of an idle session's reload before it is given up on.
pub const REFUSALS: u8 = 5;
#[derive(Clone, Debug)]
pub struct Pending {
    pub applied: Applied,
    pub id: String,
    pub conversation_key: String,
    pub provider: String,
    pub pid: u32,
    pub start: String,
    /// When it went out, and the Mod's helper then.
    pub dispatched: Option<(Instant, Option<String>)>,
    pub idle_since: Option<Instant>,
    pub refusals: u8,
}

/// What a target's folder held when its sessions were last reloaded for it:
/// the skills digest and whether the gateway is named.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub skills: String,
    pub gateway: bool,
}

/// What survives a restart: no reload runs twice for one content.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    /// The content last applied, by target.
    pub applied: BTreeMap<String, Applied>,
    /// Sessions whose plugins reloaded, with the content.
    pub loaded: BTreeMap<String, Applied>,
    /// Sessions told to restart for new tools: told once, never again.
    pub told: BTreeSet<String>,
}

#[derive(Default)]
pub struct Reloader {
    pub kept: Kept,
    pub pending: BTreeMap<String, Pending>,
    /// Notes for chats, newest last, by an id that grows across restarts.
    pub notes: VecDeque<(u64, String, String)>,
    next_note: u64,
    /// Notes not yet handed to the worker (`agent_note`).
    pub outbox: Vec<(String, String)>,
}

/// One live Claude session of this sandbox with a Mod bridge, outside shares.
#[derive(Clone, Debug)]
pub struct Session {
    pub id: String,
    pub provider: String,
    pub process_key: String,
    pub conversation_key: String,
    pub pid: u32,
    pub start: String,
    pub idle: bool,
}

/// The sessions of `provider` in a `list_agents` listing.
pub fn sessions(listed: &Value, provider: &str) -> Vec<Session> {
    listed["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|agent| agent["provider"] == provider && agent.get("shared").is_none())
        .filter_map(|agent| {
            let process_key = agent["process_key"].as_str()?.to_owned();
            if !vendetta_harness::native::local_key(&process_key) {
                return None;
            }
            let pid = u32::try_from(agent["pid"].as_u64()?).ok()?;
            let start = vendetta_protocol_rt::process::process_start(pid);
            Some(Session {
                id: agent["id"].as_str()?.to_owned(),
                provider: provider.to_owned(),
                conversation_key: agent["conversation_key"]
                    .as_str()
                    .unwrap_or(&process_key)
                    .to_owned(),
                process_key,
                pid,
                start,
                idle: matches!(agent["state"].as_str(), Some("idle" | "input"))
                    && agent["question_pending"] != true,
            })
        })
        .collect()
}

/// The Mod's helper for `provider`'s process: a plugin reload starts a new one.
pub fn helper(records: &Path, provider: &str, pid: u32, start: &str) -> Option<String> {
    let prefix = vendetta_harness::native::record_prefix(provider, pid, start);
    std::fs::read_dir(records)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let rest = name
                .strip_prefix(&prefix)?
                .strip_suffix(".json")?
                .to_owned();
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, rest))
        })
        .max()
        .map(|(_, rest)| rest)
}

impl Reloader {
    /// `session` waits for a reload once idle, for the newest `applied`: a
    /// reload not yet sent takes it over, one already sent is replaced by a
    /// fresh one, so the content that landed meanwhile is loaded.
    fn queue(&mut self, session: &Session, applied: &Applied) {
        if let Some(waiting) = self
            .pending
            .get_mut(&session.process_key)
            .filter(|waiting| waiting.dispatched.is_none())
        {
            waiting.applied = applied.clone();
            return;
        }
        self.pending.insert(
            session.process_key.clone(),
            Pending {
                applied: applied.clone(),
                id: session.id.clone(),
                conversation_key: session.conversation_key.clone(),
                provider: session.provider.clone(),
                pid: session.pid,
                start: session.start.clone(),
                dispatched: None,
                idle_since: None,
                refusals: 0,
            },
        );
    }

    /// The reload of `key` for `asked` was sent, or refused before it went out.
    /// Content that landed while it was in flight (`queue` replaced the entry's)
    /// is not the content it asked for: the entry stays to be sent again, and
    /// is never confirmed as loaded for it.
    pub fn sent(&mut self, key: &str, asked: &Applied, refused: bool, before: Option<String>) {
        let Some(entry) = self.pending.get_mut(key) else {
            return;
        };
        if &entry.applied != asked {
            entry.idle_since = None;
            entry.dispatched = None;
            entry.refusals = 0;
            return;
        }
        // Refused before it went out: waits for idle again, until it has
        // been refused too often while reading idle.
        if refused {
            entry.idle_since = None;
            entry.refusals += 1;
            if entry.refusals >= REFUSALS {
                eprintln!(
                    "vendetta-harness-claude: the reload of {key} was refused {REFUSALS} times"
                );
                self.give_up(key);
            }
            return;
        }
        // Out, or uncertain: the plugin reload restarts the Mod, whose reply is
        // lost with it. Never sent again; the Mod confirms it.
        entry.dispatched = Some((Instant::now(), before));
    }

    /// The conversations waiting for a reload: `reload_pending`.
    pub fn forced(&self) -> BTreeSet<String> {
        self.pending
            .values()
            .map(|pending| pending.conversation_key.clone())
            .collect()
    }

    /// A reload that cannot reach `key`: it is dropped and, unless the
    /// session reloaded for this revision or was told before, its chat is
    /// told once to restart. Returns whether a note was added.
    pub fn give_up(&mut self, key: &str) -> bool {
        let Some(pending) = self.pending.remove(key) else {
            return false;
        };
        if self.kept.loaded.get(key) == Some(&pending.applied)
            || !self.kept.told.insert(key.to_owned())
        {
            return false;
        }
        self.note(
            &pending.conversation_key,
            "Restart this conversation to use the new tools",
        );
        true
    }

    pub fn note(&mut self, conversation_key: &str, text: &str) {
        // Ids grow across restarts, so a host following them never skips one.
        let now = chrono::Utc::now().timestamp_millis().max(0) as u64 * 1000;
        self.next_note = (self.next_note + 1).max(now);
        self.notes
            .push_back((self.next_note, conversation_key.to_owned(), text.to_owned()));
        while self.notes.len() > NOTES {
            self.notes.pop_front();
        }
        self.outbox
            .push((conversation_key.to_owned(), text.to_owned()));
    }

    /// `tools_reload` of `target` holding `now`. Skills or a gateway that
    /// differ from the last applied queue a reload of every live session; a
    /// session with no Mod connection (`has_mod`) is told to restart now.
    /// The same content again (another revision of picks that changed no
    /// skill nor the gateway) changes nothing and names the sessions still
    /// waiting.
    pub fn ask(
        &mut self,
        target: &str,
        now: &Applied,
        live: &[Session],
        has_mod: impl Fn(&Session) -> bool,
    ) -> Vec<Value> {
        let changed = self
            .kept
            .applied
            .insert(target.to_owned(), now.clone())
            .as_ref()
            != Some(now);
        let mut sessions = Vec::new();
        for session in live {
            if changed && self.kept.loaded.get(&session.process_key) != Some(now) {
                self.queue(session, now);
                if !has_mod(session) {
                    self.give_up(&session.process_key);
                    sessions.push(json!({"conversation_key": session.conversation_key,
                        "state": "restart"}));
                    continue;
                }
            }
            if self.pending.contains_key(&session.process_key) {
                sessions.push(json!({"conversation_key": session.conversation_key,
                    "state": if session.idle { "reloading" } else { "pending" }}));
            }
        }
        sessions
    }

    /// Forgets sessions that ended.
    pub fn retain(&mut self, live: &[Session]) {
        let alive: BTreeSet<&str> = live.iter().map(|s| s.process_key.as_str()).collect();
        self.pending.retain(|key, _| alive.contains(key.as_str()));
        self.kept
            .loaded
            .retain(|key, _| alive.contains(key.as_str()));
        self.kept.told.retain(|key| alive.contains(key.as_str()));
    }
}

/// The kept part, read at start; nothing when it is missing or unreadable.
pub fn load(path: &Path) -> Kept {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes the kept part whole, private to this account.
pub fn save(path: &Path, kept: &Kept) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    let partial = path.with_extension("json.partial");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&partial)
        .with_context(|| format!("Open {}", partial.display()))?;
    file.write_all(&serde_json::to_vec(kept)?)?;
    file.sync_all()?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(key: &str, idle: bool) -> Session {
        Session {
            id: key.into(),
            provider: "claude".into(),
            process_key: key.into(),
            conversation_key: format!("c-{key}"),
            pid: 1,
            start: "1".into(),
            idle,
        }
    }

    fn content(skills: &str, gateway: bool) -> Applied {
        Applied {
            skills: skills.into(),
            gateway,
        }
    }

    #[test]
    fn changed_skills_or_gateway_queue_each_session_and_the_same_content_changes_nothing() {
        let live = [session("a", true), session("b", false)];
        let mut state = Reloader::default();
        let said = state.ask("agents", &content("sha256:1", false), &live, |_| true);
        assert_eq!(
            said,
            vec![
                json!({"conversation_key": "c-a", "state": "reloading"}),
                json!({"conversation_key": "c-b", "state": "pending"}),
            ]
        );
        assert_eq!(state.forced().len(), 2);
        // The same content again (a pick of tools moved the revision): nothing new.
        assert_eq!(
            state.ask("agents", &content("sha256:1", false), &live, |_| true),
            said
        );
        assert_eq!(state.pending.len(), 2);
        // Done: the same content asks nothing of anyone.
        state.pending.clear();
        for key in ["a", "b"] {
            state
                .kept
                .loaded
                .insert(key.into(), content("sha256:1", false));
        }
        assert!(
            state
                .ask("agents", &content("sha256:1", false), &live, |_| true)
                .is_empty()
        );
        // New skills, or the gateway coming, reload again.
        assert_eq!(
            state
                .ask("agents", &content("sha256:2", false), &live, |_| true)
                .len(),
            2
        );
        state.pending.clear();
        assert_eq!(
            state
                .ask("agents", &content("sha256:2", true), &live, |_| true)
                .len(),
            2
        );
        // Another target has its own last content.
        state.pending.clear();
        assert_eq!(
            state
                .ask("sandbox:x", &content("sha256:2", true), &live, |_| true)
                .len(),
            2
        );
    }

    #[test]
    fn a_reload_sent_for_old_content_never_confirms_the_newer_content() {
        let mut state = Reloader::default();
        let live = session("a", true);
        state.queue(&live, &content("sha256:1", true));
        // The send for v1 is in flight when v2 lands.
        let asked = state.pending["a"].applied.clone();
        state.queue(&live, &content("sha256:2", true));
        state.sent("a", &asked, false, Some("helper".into()));
        let entry = &state.pending["a"];
        assert_eq!(entry.applied, content("sha256:2", true));
        assert!(
            entry.dispatched.is_none(),
            "v2 was marked sent with no reload for it"
        );
        // Its own send then counts.
        let asked = entry.applied.clone();
        state.sent("a", &asked, false, Some("helper".into()));
        assert!(state.pending["a"].dispatched.is_some());
    }

    #[test]
    fn newer_content_replaces_one_waiting_or_sent() {
        let mut state = Reloader::default();
        let live = session("a", true);
        state.queue(&live, &content("sha256:1", true));
        state.queue(&live, &content("sha256:2", true));
        assert_eq!(state.pending["a"].applied, content("sha256:2", true));
        state.pending.get_mut("a").unwrap().dispatched = Some((Instant::now(), None));
        state.queue(&live, &content("sha256:3", true));
        assert_eq!(state.pending["a"].applied, content("sha256:3", true));
        assert!(state.pending["a"].dispatched.is_none());
    }

    #[test]
    fn a_session_with_no_mod_is_told_to_restart_once_per_session() {
        let live = [session("a", true)];
        let mut state = Reloader::default();
        let said = state.ask("agents", &content("sha256:1", false), &live, |_| false);
        assert_eq!(
            said,
            vec![json!({"conversation_key": "c-a", "state": "restart"})]
        );
        assert_eq!(state.notes.len(), 1);
        state.ask("agents", &content("sha256:2", true), &live, |_| false);
        assert_eq!(state.notes.len(), 1);
        assert!(state.pending.is_empty());
    }

    #[test]
    fn a_session_that_reloaded_for_the_content_is_never_told_to_restart() {
        let mut state = Reloader::default();
        state.queue(&session("a", true), &content("sha256:5", true));
        state
            .kept
            .loaded
            .insert("a".into(), content("sha256:5", true));
        assert!(!state.give_up("a"));
        assert!(state.notes.is_empty());
    }

    #[test]
    fn what_is_kept_survives_a_restart_and_reloads_nothing_twice() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("harness-claude/shared-reload.json");
        assert_eq!(load(&path), Kept::default());
        let live = [session("a", true)];
        let mut state = Reloader::default();
        state.ask("agents", &content("sha256:7", true), &live, |_| true);
        state.pending.clear();
        state
            .kept
            .loaded
            .insert("a".into(), content("sha256:7", true));
        save(&path, &state.kept).unwrap();
        let mut again = Reloader {
            kept: load(&path),
            ..Reloader::default()
        };
        assert_eq!(again.kept, state.kept);
        let said = again.ask("agents", &content("sha256:7", true), &live, |_| true);
        assert!(said.is_empty() && again.pending.is_empty(), "{said:?}");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn note_ids_grow_across_a_restart() {
        let mut first = Reloader::default();
        first.note("c", "one");
        let id = first.notes[0].0;
        let mut second = Reloader::default();
        second.note("c", "two");
        assert!(second.notes[0].0 >= id);
    }
}
