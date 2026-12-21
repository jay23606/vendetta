//! Hook journal scanner: tracks file fingerprints and deduplicates turn
//! activity entries within expiry bounds.

use super::{EXPIRY, POLL};
use anyhow::{Result, bail};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use vendetta_agents::agents::history::{Activity, Entry};
const MAX_FILES: usize = 4096;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 16 * 1024;
const MAX_SEEN: usize = 16_384;
// State files must never follow a symlink supplied by another process.
const NOFOLLOW: i32 = libc::O_NOFOLLOW;

#[derive(Hash, PartialEq, Eq)]
pub(super) struct Identity {
    boot: String,
    provider: String,
    pid: u32,
    process_start: String,
    session_id: String,
    updated_ms: i64,
    activity: u8,
}

#[derive(PartialEq, Eq)]
pub(super) struct Fingerprint {
    device: u64,
    inode: u64,
    length: u64,
    seconds: i64,
    nanos: i64,
}

impl Fingerprint {
    fn of(meta: &fs::Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
            length: meta.len(),
            seconds: meta.mtime(),
            nanos: meta.mtime_nsec(),
        }
    }
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct TurnKey {
    boot: String,
    provider: String,
    pid: u32,
    process_start: String,
    session_id: String,
}

fn turn_key(entry: &Entry) -> TurnKey {
    TurnKey {
        boot: entry.boot.clone(),
        provider: entry.provider.clone(),
        pid: entry.pid,
        process_start: entry.process_start.clone(),
        session_id: entry.session_id.clone(),
    }
}

pub(super) struct Scanner {
    baseline: i64,
    pub(super) files: HashMap<PathBuf, (Fingerprint, u64)>,
    generation: u64,
    pub(super) seen: HashMap<Identity, i64>,
    /// Earliest `Working` timestamp seen since the last finished turn, per
    /// conversation, so a quick turn with no reply never borrows an older one.
    started: HashMap<TurnKey, i64>,
    /// Latest `Completed`/`Error` timestamp seen per conversation, so re-reading
    /// a journal never re-applies an earlier turn's `Working` entry.
    completed: HashMap<TurnKey, i64>,
}

impl Scanner {
    pub(super) fn new(baseline: i64) -> Self {
        Self {
            baseline,
            files: HashMap::new(),
            generation: 0,
            seen: HashMap::new(),
            started: HashMap::new(),
            completed: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub(super) fn accept(&mut self, entry: &Entry, now: i64) -> Option<Duration> {
        self.accept_with_start(entry, now)
            .map(|(remaining, _)| remaining)
    }

    fn accept_with_start(&mut self, entry: &Entry, now: i64) -> Option<(Duration, Option<i64>)> {
        let activity = entry.activity?;
        if activity == Activity::Working {
            let key = turn_key(entry);
            let past = self.completed.get(&key).copied().unwrap_or(i64::MIN);
            if entry.updated_ms > past
                && now.saturating_sub(entry.updated_ms) < 24 * 60 * 60 * 1000
                && (self.started.len() < MAX_SEEN || self.started.contains_key(&key))
            {
                self.started.entry(key).or_insert(entry.updated_ms);
            }
            return None;
        }
        let turn_started = if matches!(activity, Activity::Completed | Activity::Error) {
            let key = turn_key(entry);
            if self.completed.len() < MAX_SEEN || self.completed.contains_key(&key) {
                let slot = self
                    .completed
                    .entry(key.clone())
                    .or_insert(entry.updated_ms);
                *slot = (*slot).max(entry.updated_ms);
            }
            self.started.remove(&key)
        } else {
            None
        };
        // A hook can be written after this poll captured `now`. Give that race one
        // poll of clock grace rather than caching the file and losing its event.
        let age = now.saturating_sub(entry.updated_ms);
        if !activity.attention()
            || entry.updated_ms <= self.baseline
            || age < -(POLL.as_millis() as i64)
            || age >= EXPIRY.as_millis() as i64
        {
            return None;
        }
        if !vendetta_agents::agents::harness::capabilities(&entry.provider).launchable {
            return None;
        }
        let bytes = [
            &entry.boot,
            &entry.server,
            &entry.provider,
            &entry.process_start,
            &entry.session_id,
            &entry.title,
            &entry.detail,
            &entry.cwd,
            &entry.session_file,
            &entry.project,
            &entry.tab,
            &entry.pane,
            &entry.tmux_session,
        ]
        .iter()
        .map(|value| value.len())
        .sum::<usize>();
        if bytes > MAX_ENTRY_BYTES || self.seen.len() >= MAX_SEEN {
            return None;
        }
        let identity = Identity {
            boot: entry.boot.clone(),
            provider: entry.provider.clone(),
            pid: entry.pid,
            process_start: entry.process_start.clone(),
            session_id: entry.session_id.clone(),
            updated_ms: entry.updated_ms,
            activity: activity as u8,
        };
        if self.seen.contains_key(&identity) {
            return None;
        }
        self.seen.insert(identity, entry.updated_ms);
        Some((
            EXPIRY - Duration::from_millis(age.max(0) as u64),
            turn_started,
        ))
    }

    #[cfg(test)]
    pub(super) fn scan(
        &mut self,
        directory: &Path,
        now: i64,
        mut receive: impl FnMut(Entry, Duration),
    ) -> Result<()> {
        self.scan_with(directory, now, |entry, remaining, _| {
            receive(entry, remaining)
        })
    }

    pub(super) fn scan_with(
        &mut self,
        directory: &Path,
        now: i64,
        mut receive: impl FnMut(Entry, Duration, Option<i64>),
    ) -> Result<()> {
        self.seen
            .retain(|_, updated| now.saturating_sub(*updated) < EXPIRY.as_millis() as i64);
        self.started
            .retain(|_, started| now.saturating_sub(*started) < 24 * 60 * 60 * 1000);
        self.completed
            .retain(|_, completed| now.saturating_sub(*completed) < 24 * 60 * 60 * 1000);
        self.generation = self.generation.wrapping_add(1);
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.files.clear();
                return Ok(());
            }
            Err(_) => bail!(
                "Cannot read hook journals for notifications; check state directory permissions"
            ),
        };
        let mut count = 0;
        for file in entries.flatten() {
            let name = file.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with("hook-") || !name.ends_with(".json") {
                continue;
            }
            count += 1;
            if count > MAX_FILES {
                break;
            }
            let path = file.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let fingerprint = Fingerprint::of(&meta);
            if let Some((previous, generation)) = self.files.get_mut(&path) {
                *generation = self.generation;
                if *previous == fingerprint {
                    continue;
                }
            }
            self.files
                .insert(path.clone(), (fingerprint, self.generation));
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(file) = OpenOptions::new()
                .read(true)
                .custom_flags(NOFOLLOW)
                .open(path)
            else {
                continue;
            };
            if !file
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_FILE_BYTES)
            {
                continue;
            }
            let mut raw = Vec::with_capacity(meta.len() as usize);
            if file.take(MAX_FILE_BYTES + 1).read_to_end(&mut raw).is_err()
                || raw.len() > MAX_FILE_BYTES as usize
            {
                continue;
            }
            let Ok(entries) = serde_json::from_slice::<Vec<Entry>>(&raw) else {
                continue;
            };
            if entries.len() > 256 {
                continue;
            }
            for entry in entries {
                if let Some((remaining, turn_started)) = self.accept_with_start(&entry, now) {
                    receive(entry, remaining, turn_started);
                }
            }
        }
        self.files
            .retain(|_, (_, generation)| *generation == self.generation);
        Ok(())
    }
}
