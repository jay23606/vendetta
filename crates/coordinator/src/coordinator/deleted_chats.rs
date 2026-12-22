//! Conversations deleted anywhere in the fleet whose chats may still be in the
//! coordinator's app (docs/dev/coordinator-apps.md, "Relay"): kept in
//! `deleted-chats.json` until the worker the app is relayed to deleted their
//! chats, so an app, worker, or coordinator that was away meanwhile catches up.
//! Keys only, wrapped as their worker's.

use anyhow::{Context, Result};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// The most keys one `delete_bound_chats` names.
const CHUNK: usize = 32;
/// The most keys kept; the oldest go past it.
const MAX: usize = 16_384;
/// The pauses between tries that delete nothing: the first, doubled up to the last.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LAST_PAUSE: Duration = Duration::from_secs(300);

pub struct DeletedChats {
    path: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    keys: VecDeque<String>,
    /// Try now: a key came, or the app connected.
    woken: bool,
}

impl DeletedChats {
    pub fn open(path: PathBuf) -> Result<Self> {
        let keys = vendetta_protocol_rt::load_json(&path, super::MAX_STATE)?;
        Ok(Self {
            path,
            state: Mutex::new(State { keys, woken: true }),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps `keys`, saved before it returns: whoever told them forgets them then.
    pub fn add(&self, keys: Vec<String>) -> Result<()> {
        let mut state = self.lock();
        let mut waiting = state.keys.clone();
        for key in keys {
            if !waiting.contains(&key) {
                waiting.push_back(key);
            }
        }
        let over = waiting.len().saturating_sub(MAX);
        waiting.drain(..over);
        self.save(&waiting)?;
        state.keys = waiting;
        state.woken = true;
        self.changed.notify_all();
        Ok(())
    }

    /// The app may be connected again: what waits is tried now.
    pub fn wake(&self) {
        self.lock().woken = true;
        self.changed.notify_all();
    }

    /// Has `delete` take the waiting keys, a chunk at a time, for as long as
    /// the coordinator runs. It gives the keys left to try again.
    pub fn run(&self, mut delete: impl FnMut(&[String]) -> Result<Vec<String>>) {
        let mut pause = Duration::ZERO;
        let mut said = None;
        loop {
            let (chunk, woken) = self.next(pause);
            if woken {
                pause = Duration::ZERO;
            }
            let left = match delete(&chunk) {
                Ok(left) => {
                    said = None;
                    left
                }
                Err(error) => {
                    // Said when its reason changes, never at each try.
                    let reason = format!("{error:#}");
                    if said.as_ref() != Some(&reason) {
                        eprintln!("Coordinator: its app's chats of deleted agents wait: {reason}");
                        said = Some(reason);
                    }
                    chunk.clone()
                }
            };
            pause = if left.len() < chunk.len() {
                Duration::ZERO
            } else {
                (pause * 2).clamp(
                    vendetta_protocol::timer("DELETED_CHATS", FIRST_PAUSE),
                    LAST_PAUSE,
                )
            };
            self.settle(&chunk, left);
        }
    }

    /// The next keys to try, once there are any and `pause` passed or something
    /// woke it, and whether it was woken.
    fn next(&self, pause: Duration) -> (Vec<String>, bool) {
        let until = Instant::now() + pause;
        let mut state = self.lock();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if !state.keys.is_empty() && (state.woken || left.is_zero()) {
                let woken = std::mem::take(&mut state.woken);
                return (state.keys.iter().take(CHUNK).cloned().collect(), woken);
            }
            state = if state.keys.is_empty() {
                self.changed.wait(state).unwrap_or_else(|p| p.into_inner())
            } else {
                self.changed
                    .wait_timeout(state, left)
                    .unwrap_or_else(|p| p.into_inner())
                    .0
            };
        }
    }

    /// Forgets the tried keys but those `left`, which go behind the others.
    fn settle(&self, tried: &[String], left: Vec<String>) {
        let mut state = self.lock();
        let before = state.keys.len();
        state.keys.retain(|key| !tried.contains(key));
        state.keys.extend(left);
        if state.keys.len() != before
            && let Err(error) = self.save(&state.keys)
        {
            // Tried again after a restart, when nothing is left to delete.
            eprintln!("Coordinator: {error:#}");
        }
    }

    fn save(&self, keys: &VecDeque<String>) -> Result<()> {
        vendetta_protocol_rt::write_private(&self.path, &serde_json::to_vec(keys)?)
            .context("Keep the deleted agents' chats still to delete")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};

    fn keys(range: std::ops::Range<usize>) -> Vec<String> {
        range.map(|n| format!("k{n}")).collect()
    }

    fn waiting(chats: &DeletedChats) -> Vec<String> {
        chats.lock().keys.iter().cloned().collect()
    }

    #[test]
    fn keys_wait_across_a_restart_once_each_and_the_oldest_go_past_the_cap() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("deleted-chats.json");
        let chats = DeletedChats::open(path.clone()).unwrap();
        chats.add(keys(0..3)).unwrap();
        chats.add(keys(2..4)).unwrap();
        drop(chats);
        let chats = DeletedChats::open(path).unwrap();
        assert_eq!(waiting(&chats), keys(0..4));
        chats.add(keys(4..MAX + 1)).unwrap();
        assert_eq!(waiting(&chats), keys(1..MAX + 1));
    }

    #[test]
    fn what_is_left_is_tried_again_when_woken_and_what_was_deleted_never() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("deleted-chats.json");
        let chats = Arc::new(DeletedChats::open(path.clone()).unwrap());
        chats.add(keys(0..3)).unwrap();
        let (tried, tries) = mpsc::channel();
        let (answer, answers) = mpsc::channel::<Result<Vec<String>>>();
        let running = chats.clone();
        std::thread::spawn(move || {
            running.run(|chunk| {
                tried.send(chunk.to_vec()).unwrap();
                answers.recv().unwrap()
            });
        });
        let next = || tries.recv_timeout(Duration::from_secs(30)).unwrap();
        // The app is away: all wait.
        assert_eq!(next(), keys(0..3));
        answer.send(Err(anyhow::anyhow!("away"))).unwrap();
        // One of them could not be asked about: it alone is tried again.
        chats.wake();
        assert_eq!(next(), keys(0..3));
        answer.send(Ok(keys(1..2))).unwrap();
        assert_eq!(next(), keys(1..2));
        assert_eq!(
            waiting(&DeletedChats::open(path.clone()).unwrap()),
            keys(1..2)
        );
        // One deleted while it was asked is not lost.
        chats.add(keys(7..8)).unwrap();
        answer.send(Ok(Vec::new())).unwrap();
        assert_eq!(next(), keys(7..8));
        answer.send(Ok(Vec::new())).unwrap();
        chats.add(keys(9..10)).unwrap();
        assert_eq!(next(), keys(9..10));
        assert_eq!(waiting(&DeletedChats::open(path).unwrap()), keys(9..10));
    }
}
