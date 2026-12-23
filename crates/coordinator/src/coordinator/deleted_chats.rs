//! Conversations deleted anywhere in the fleet whose chats may still be in the
//! coordinator's app (docs/dev/coordinator-apps.md, "Relay"): kept in
//! `deleted-chats.json` until the worker the app is relayed to deleted their
//! chats, so an app, worker, or coordinator that was away meanwhile catches up.
//! Keys only, a conversation's wrapped as its worker's.

use anyhow::{Context, Result};
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use vendetta_protocol::rpc::deletions::DeletedConversation;

/// The most conversations one `delete_bound_chats` names.
const CHUNK: usize = 32;
/// The most conversations kept; the oldest go past it.
const MAX: usize = 16_384;
/// The pauses between tries that delete nothing: the first, doubled up to the last.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const LAST_PAUSE: Duration = Duration::from_secs(300);

pub struct DeletedChats {
    path: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
}

type Waiting = VecDeque<DeletedConversation>;

struct State {
    waiting: Waiting,
    /// Those being tried now: saved with the waiting until they are settled.
    trying: Vec<DeletedConversation>,
    /// Try now: one came, or the app connected.
    woken: bool,
}

impl DeletedChats {
    pub fn open(path: PathBuf) -> Result<Self> {
        let waiting = vendetta_protocol_rt::load_json(&path, super::MAX_STATE)?;
        Ok(Self {
            path,
            state: Mutex::new(State {
                waiting,
                trying: Vec::new(),
                woken: true,
            }),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps `deleted`, saved before it returns: whoever told them forgets them then.
    pub fn add(&self, deleted: Vec<DeletedConversation>) -> Result<()> {
        let mut state = self.lock();
        let mut waiting = state.waiting.clone();
        merge(&mut waiting, deleted);
        self.save(&state.trying, &waiting)?;
        state.waiting = waiting;
        state.woken = true;
        self.changed.notify_all();
        Ok(())
    }

    /// The app may be connected again: what waits is tried now.
    pub fn wake(&self) {
        self.lock().woken = true;
        self.changed.notify_all();
    }

    /// Has `delete` take the waiting conversations, a chunk at a time, for as
    /// long as the coordinator runs. It gives the keys left to try again.
    pub fn run(&self, mut delete: impl FnMut(&[DeletedConversation]) -> Result<Vec<String>>) {
        let mut pause = Duration::ZERO;
        let mut said = None;
        loop {
            let (chunk, woken) = self.next(pause);
            if woken {
                pause = Duration::ZERO;
            }
            let tried = chunk.len();
            let left: Vec<_> = match delete(&chunk) {
                Ok(left) => {
                    said = None;
                    let left = |one: &DeletedConversation| left.contains(&one.conversation);
                    chunk.into_iter().filter(left).collect()
                }
                Err(error) => {
                    // Said when its reason changes, never at each try.
                    let reason = format!("{error:#}");
                    if said.as_ref() != Some(&reason) {
                        eprintln!("Coordinator: its app's chats of deleted agents wait: {reason}");
                        said = Some(reason);
                    }
                    chunk
                }
            };
            pause = if left.len() < tried {
                Duration::ZERO
            } else {
                (pause * 2).clamp(
                    vendetta_protocol::timer("DELETED_CHATS", FIRST_PAUSE),
                    LAST_PAUSE,
                )
            };
            self.settle(left);
        }
    }

    /// The next to try, once there are any and `pause` passed or something
    /// woke it, and whether it was woken.
    fn next(&self, pause: Duration) -> (Vec<DeletedConversation>, bool) {
        let until = Instant::now() + pause;
        let mut state = self.lock();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if !state.waiting.is_empty() && (state.woken || left.is_zero()) {
                let woken = std::mem::take(&mut state.woken);
                let chunk = state.waiting.len().min(CHUNK);
                state.trying = state.waiting.drain(..chunk).collect();
                return (state.trying.clone(), woken);
            }
            state = if state.waiting.is_empty() {
                self.changed.wait(state).unwrap_or_else(|p| p.into_inner())
            } else {
                self.changed
                    .wait_timeout(state, left)
                    .unwrap_or_else(|p| p.into_inner())
                    .0
            };
        }
    }

    /// Forgets the tried but those `left`, which go behind the others. One
    /// deleted again meanwhile waits already, and stays.
    fn settle(&self, left: Vec<DeletedConversation>) {
        let mut state = self.lock();
        let settled = left.len() < state.trying.len();
        state.trying.clear();
        merge(&mut state.waiting, left);
        if settled && let Err(error) = self.save(&[], &state.waiting) {
            // Tried again after a restart, when nothing is left to delete.
            eprintln!("Coordinator: {error:#}");
        }
    }

    fn save(&self, trying: &[DeletedConversation], waiting: &Waiting) -> Result<()> {
        let all: Vec<_> = trying.iter().chain(waiting).collect();
        vendetta_protocol_rt::write_private(&self.path, &serde_json::to_vec(&all)?)
            .context("Keep the deleted agents' chats still to delete")
    }
}

/// Puts `more` behind the `waiting`, each conversation once with every process
/// it was deleted under, and drops the oldest past [`MAX`].
fn merge(waiting: &mut Waiting, more: Vec<DeletedConversation>) {
    let at: HashMap<String, usize> = waiting
        .iter()
        .enumerate()
        .map(|(at, one)| (one.conversation.clone(), at))
        .collect();
    for one in more {
        let Some(&at) = at.get(&one.conversation) else {
            waiting.push_back(one);
            continue;
        };
        for process in one.processes {
            if !waiting[at].processes.contains(&process) {
                waiting[at].processes.push(process);
            }
        }
    }
    let over = waiting.len().saturating_sub(MAX);
    waiting.drain(..over);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};

    fn deleted(range: std::ops::Range<usize>) -> Vec<DeletedConversation> {
        range
            .map(|n| DeletedConversation {
                conversation: format!("k{n}"),
                processes: vec!["p".into()],
            })
            .collect()
    }

    fn waiting(chats: &DeletedChats) -> Vec<DeletedConversation> {
        chats.lock().waiting.iter().cloned().collect()
    }

    #[test]
    fn deletions_wait_across_a_restart_once_each_and_the_oldest_go_past_the_cap() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("deleted-chats.json");
        let chats = DeletedChats::open(path.clone()).unwrap();
        chats.add(deleted(0..3)).unwrap();
        chats.add(deleted(2..4)).unwrap();
        // Tried as the coordinator stops: not lost.
        assert_eq!(chats.next(Duration::ZERO).0, deleted(0..4));
        chats.add(deleted(4..5)).unwrap();
        drop(chats);
        let chats = DeletedChats::open(path).unwrap();
        assert_eq!(waiting(&chats), deleted(0..5));
        chats.add(deleted(5..MAX + 1)).unwrap();
        assert_eq!(waiting(&chats), deleted(1..MAX + 1));
    }

    #[test]
    fn a_conversation_deleted_again_while_it_is_tried_is_tried_again() {
        let directory = tempfile::tempdir().unwrap();
        let chats = DeletedChats::open(directory.path().join("deleted-chats.json")).unwrap();
        chats.add(deleted(0..1)).unwrap();
        chats.next(Duration::ZERO);
        let again = DeletedConversation {
            processes: vec!["q".into()],
            ..deleted(0..1).remove(0)
        };
        chats.add(vec![again.clone()]).unwrap();
        chats.settle(Vec::new());
        assert_eq!(waiting(&chats), [again]);
        // Left meanwhile, it waits once, under both its processes.
        chats.next(Duration::ZERO);
        chats.add(deleted(0..1)).unwrap();
        let trying = chats.lock().trying.clone();
        chats.settle(trying);
        assert_eq!(waiting(&chats)[0].processes, ["p", "q"]);
        assert_eq!(waiting(&chats).len(), 1);
    }

    #[test]
    fn what_is_left_is_tried_again_when_woken_and_what_was_deleted_never() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("deleted-chats.json");
        let chats = Arc::new(DeletedChats::open(path.clone()).unwrap());
        chats.add(deleted(0..3)).unwrap();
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
        assert_eq!(next(), deleted(0..3));
        answer.send(Err(anyhow::anyhow!("away"))).unwrap();
        // One of them could not be asked about: it alone is tried again.
        chats.wake();
        assert_eq!(next(), deleted(0..3));
        answer.send(Ok(vec!["k1".into()])).unwrap();
        assert_eq!(next(), deleted(1..2));
        assert_eq!(
            waiting(&DeletedChats::open(path.clone()).unwrap()),
            deleted(1..2)
        );
        // One deleted while it was asked is not lost.
        chats.add(deleted(7..8)).unwrap();
        answer.send(Ok(Vec::new())).unwrap();
        assert_eq!(next(), deleted(7..8));
        answer.send(Ok(Vec::new())).unwrap();
        chats.add(deleted(9..10)).unwrap();
        assert_eq!(next(), deleted(9..10));
        assert_eq!(waiting(&DeletedChats::open(path).unwrap()), deleted(9..10));
    }
}
