//! What the scan asks live agents' harnesses, which it never waits on: the
//! transcripts each harness watches for its agents' status, and
//! conversations' titles as each harness keeps them. Both go to
//! the `harness-calls` thread; the scan reads what came back on a later pass.

use crate::agents::harness_link;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use vendetta_harness::wire::{TitleQuery, Titles, Watched};

vendetta_instance::instance_local! {
    /// The watch set each harness was last sent.
    static WATCHED: Mutex<BTreeMap<String, Vec<Watched>>> = Mutex::new(BTreeMap::new());
}

/// Sends each harness the agents it watches when that set changed. Only
/// the worker watches: a command that lists agents reads their records.
pub(super) fn watch(mut sets: BTreeMap<String, Vec<Watched>>) {
    if !vendetta_base::in_worker() {
        return;
    }
    // A harness whose plugin runs only while asked for runs while it has agents.
    for (id, set) in &sets {
        if !set.is_empty() {
            crate::agents::harness_plugins::wake(id);
        }
    }
    let mut watched = WATCHED.lock().unwrap();
    let ids: HashSet<String> = sets.keys().chain(watched.keys()).cloned().collect();
    for id in ids {
        let mut set = sets.remove(&id).unwrap_or_default();
        set.sort_by(|left, right| (left.pid, &left.path).cmp(&(right.pid, &right.path)));
        // Two terminals may show one conversation.
        set.dedup();
        if watched.get(&id) == Some(&set) {
            continue;
        }
        let sent = set.clone();
        let harness = id.clone();
        let queued = harness_link::later(move || {
            let answer = harness_link::link(&harness).and_then(|link| link.get().watch(&sent));
            if answer.is_err() {
                // Asked again on the next pass.
                WATCHED.lock().unwrap().remove(&harness);
            }
        });
        if queued {
            if set.is_empty() {
                watched.remove(&id);
            } else {
                watched.insert(id, set);
            }
        }
    }
}

/// Harness `id`'s plugin started serving it again: the next pass sends it
/// its watch set whatever it was sent before.
pub fn rewatch(id: &str) {
    WATCHED.lock().unwrap().remove(id);
}

type Stamp = Option<(u64, SystemTime)>;

fn stamp(path: &PathBuf) -> Stamp {
    std::fs::metadata(path)
        .ok()
        .and_then(|metadata| Some((metadata.len(), metadata.modified().ok()?)))
}

/// What a harness last said of a conversation's title.
#[derive(Default)]
struct Known {
    title: Option<String>,
    /// The files whose change asks again, as they were then: those the
    /// harness named, its transcript or a title index. omp rewrites its
    /// transcript's title slot in place once it names the conversation, after
    /// the first ask. Empty while the harness has nothing of it yet: asked
    /// again after `wait`.
    watch: Vec<(PathBuf, Stamp)>,
    asking: bool,
    /// How long an answer that named no file stands, twice as long each time
    /// up to [`SETTLED`]: the harness looked through its folders for it.
    wait: Duration,
    /// The agent's last activity when last asked: activity since may have
    /// written the transcript, so waiting starts over.
    active_ms: i64,
    /// When it was last asked; a transcript that changes on every streamed
    /// record asks again at most each [`RECHECK`].
    asked: Option<Instant>,
    /// Its last ask had no answer: asked again after [`RECHECK`], whatever
    /// its files say.
    failed: bool,
}

/// The shortest time between two asks for one conversation's title.
const RECHECK: Duration = Duration::from_secs(5);

/// The longest between two asks about a conversation its harness has nothing
/// of yet, such as one opened and left before its first prompt.
const SETTLED: Duration = Duration::from_secs(60);

impl Known {
    /// Whether to ask the harness again at `now`, the agent last active at
    /// `active_ms`.
    fn due(&self, now: Instant, active_ms: i64) -> bool {
        let Some(asked) = self.asked else {
            return !self.asking;
        };
        let since = now.saturating_duration_since(asked);
        if self.asking || since < RECHECK {
            return false;
        }
        if self.failed {
            return true;
        }
        if self.watch.is_empty() {
            return since >= self.wait || active_ms != self.active_ms;
        }
        self.watch.iter().any(|(path, was)| stamp(path) != *was)
    }

    /// Asks at `now`, the agent last active at `active_ms`.
    fn ask(&mut self, now: Instant, active_ms: i64) {
        if active_ms != self.active_ms {
            self.wait = Duration::ZERO;
        }
        self.active_ms = active_ms;
        self.asked = Some(now);
        self.asking = true;
        self.failed = false;
    }

    /// The ask ended at `now` with no answer, as while the harness's plugin is
    /// down: what is known stands. The wait counts from here, as a call to a
    /// plugin that is starting may itself take longer than [`RECHECK`].
    fn unanswered(&mut self, now: Instant) {
        self.asked = Some(now);
        self.asking = false;
        self.failed = true;
    }

    /// The harness's `answer` about `session_id`, `before` being files as
    /// they were stamped before it read them, so a write while it read asks
    /// again. One it names for the first time was not: it asks once more.
    fn answered(&mut self, mut answer: Titles, session_id: &str, before: &[(PathBuf, Stamp)]) {
        self.asking = false;
        self.title = answer.titles.remove(session_id);
        self.watch = answer
            .watch
            .into_iter()
            .map(|path| {
                let was = before.iter().find(|(known, _)| *known == path);
                let was = was.and_then(|(_, stamp)| *stamp);
                (path, was)
            })
            .collect();
        self.wait = if self.watch.is_empty() {
            (self.wait * 2).clamp(RECHECK, SETTLED)
        } else {
            Duration::ZERO
        };
    }
}

vendetta_instance::instance_local! {
    /// Titles by harness and conversation.
    static TITLES: Mutex<Option<HashMap<(String, String), Known>>> = Mutex::new(None);
}

/// Conversation `session_id`'s title as harness `id` keeps it, in a title
/// index, a store of its own, or the transcript itself: one of those `paths`
/// lists (the files its agent, last active at `active_ms`, holds open),
/// called only when it is time to ask, else the one the harness finds by the
/// conversation's id. Asked again when a file the harness named changed.
pub(super) fn title(
    id: &str,
    session_id: &str,
    active_ms: i64,
    paths: impl FnOnce() -> Vec<PathBuf>,
) -> Option<String> {
    if !vendetta_base::in_worker() {
        return None;
    }
    let key = (id.to_owned(), session_id.to_owned());
    let mut titles = TITLES.lock().unwrap();
    let known = titles
        .get_or_insert_with(HashMap::new)
        .entry(key.clone())
        .or_default();
    let now = Instant::now();
    if known.due(now, active_ms) {
        known.ask(now, active_ms);
        let mut paths = paths();
        let query = |path: Option<&PathBuf>| TitleQuery {
            session_id: session_id.to_owned(),
            path: path.cloned(),
        };
        let queries: Vec<TitleQuery> = if paths.is_empty() {
            vec![query(None)]
        } else {
            paths.iter().map(|path| query(Some(path))).collect()
        };
        paths.extend(known.watch.iter().map(|(path, _)| path.clone()));
        let queued = harness_link::later(move || {
            // Stamped before the read: a write while it reads asks again.
            let before: Vec<(PathBuf, Stamp)> = paths
                .into_iter()
                .map(|path| {
                    let stamp = stamp(&path);
                    (path, stamp)
                })
                .collect();
            let answer = harness_link::link(&key.0).and_then(|link| link.get().titles(&queries));
            let mut titles = TITLES.lock().unwrap();
            let Some(known) = titles.get_or_insert_with(HashMap::new).get_mut(&key) else {
                return;
            };
            match answer {
                Ok(answer) => known.answered(answer, &key.1, &before),
                Err(_) => known.unanswered(Instant::now()),
            }
        });
        if !queued {
            known.unanswered(now);
        }
    }
    known.title.clone()
}

/// Forgets the titles of conversations no live agent holds.
pub(super) fn keep_titles(live: &HashSet<(String, String)>) {
    if let Some(titles) = TITLES.lock().unwrap().as_mut() {
        titles.retain(|key, known| known.asking || live.contains(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamped(path: &PathBuf) -> Vec<(PathBuf, Stamp)> {
        vec![(path.clone(), stamp(path))]
    }

    /// omp names a conversation after its first ask, rewriting the title slot
    /// at its transcript's head in place: that rewrite asks again, once
    /// [`RECHECK`] has passed.
    #[test]
    fn a_title_written_into_the_transcript_after_the_first_ask_is_asked_for_again() {
        let directory = vendetta_layers_testing::tempdir().unwrap();
        let transcript = directory.path().join("session.jsonl");
        let header = |title: &str| {
            format!(
                "{{\"type\":\"title\",\"v\":1,\"title\":\"{title:<24}\"}}\n{{\"type\":\"session\",\"id\":\"first\"}}\n"
            )
        };
        std::fs::write(&transcript, header("")).unwrap();
        let answer = |title: Option<&str>| Titles {
            titles: title
                .map(|title| ("first".to_owned(), title.to_owned()))
                .into_iter()
                .collect(),
            watch: vec![transcript.clone()],
        };
        let mut known = Known::default();
        let asked = Instant::now();
        assert!(known.due(asked, 1), "never asked");
        known.ask(asked, 1);
        assert!(!known.due(asked + RECHECK, 1), "one ask at a time");
        known.answered(answer(None), "first", &stamped(&transcript));
        assert_eq!(known.title, None);
        let later = asked + RECHECK;
        assert!(!known.due(later, 2), "nothing changed in the file");

        // The same length: only its modification time tells.
        std::fs::write(&transcript, header("Fix titles")).unwrap();
        let file = std::fs::File::options()
            .write(true)
            .open(&transcript)
            .unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(1))
            .unwrap();
        assert!(!known.due(asked, 2), "asked again only after RECHECK");
        assert!(known.due(later, 2), "the rewritten title slot asks again");

        known.ask(later, 2);
        known.answered(answer(Some("Fix titles")), "first", &stamped(&transcript));
        assert_eq!(known.title.as_deref(), Some("Fix titles"));
        assert!(!known.due(later + RECHECK, 2));
    }

    /// A title index written while the harness read it: stamped before the
    /// read, the write asks again. So does a file named for the first time,
    /// which nothing had stamped.
    #[test]
    fn an_index_written_during_the_read_asks_again() {
        let directory = vendetta_layers_testing::tempdir().unwrap();
        let index = directory.path().join("index.db");
        std::fs::write(&index, "a").unwrap();
        let answer = || Titles {
            titles: Default::default(),
            watch: vec![index.clone()],
        };
        let mut known = Known::default();
        let asked = Instant::now();
        known.ask(asked, 1);
        known.answered(answer(), "first", &[]);
        assert!(known.due(asked + RECHECK, 1), "never stamped before a read");
        known.ask(asked + RECHECK, 1);
        let before = stamped(&index);
        // Written after the read, before the answer arrived.
        std::fs::write(&index, "ab").unwrap();
        known.answered(answer(), "first", &before);
        let later = asked + RECHECK * 2;
        assert!(known.due(later, 1), "the write asks again");
        known.ask(later, 1);
        known.answered(answer(), "first", &stamped(&index));
        assert!(!known.due(later + RECHECK, 1));
    }

    /// A harness with nothing of a conversation yet is asked less and less
    /// often, as each ask looks through its folders, until its agent does
    /// something.
    #[test]
    fn a_conversation_not_recorded_yet_is_asked_about_less_and_less() {
        let mut known = Known::default();
        let mut now = Instant::now();
        let mut waits = Vec::new();
        for _ in 0..6 {
            known.ask(now, 1);
            known.answered(Titles::default(), "first", &[]);
            assert!(!known.due(now + known.wait - Duration::from_millis(1), 1));
            assert!(known.due(now + known.wait, 1));
            waits.push(known.wait.as_secs());
            now += known.wait;
        }
        assert_eq!(waits, [5, 10, 20, 40, 60, 60]);
        known.ask(now, 1);
        known.answered(Titles::default(), "first", &[]);
        assert!(!known.due(now, 2), "just asked");
        assert!(known.due(now + RECHECK, 2), "its first prompt");
        known.ask(now + RECHECK, 2);
        known.answered(Titles::default(), "first", &[]);
        assert_eq!(known.wait, RECHECK);
    }

    /// While a harness's plugin is down, its agents' titles are asked for once
    /// each [`RECHECK`], not on every scan, and the one known stays.
    #[test]
    fn an_ask_without_an_answer_is_repeated_only_after_recheck() {
        let directory = vendetta_layers_testing::tempdir().unwrap();
        let transcript = directory.path().join("session.jsonl");
        std::fs::write(&transcript, "a").unwrap();
        let mut known = Known::default();
        let mut now = Instant::now();
        let titled = Titles {
            titles: [("first".to_owned(), "Fix titles".to_owned())].into(),
            watch: vec![transcript.clone()],
        };
        known.ask(now, 1);
        known.answered(titled.clone(), "first", &[]);
        for _ in 0..2 {
            now += RECHECK;
            known.ask(now, 1);
            // A call that waited for its plugin to start before it failed.
            now += RECHECK * 2;
            known.unanswered(now);
            assert!(!known.due(now + RECHECK - Duration::from_millis(1), 2));
            assert!(known.due(now + RECHECK, 1), "its files did not change");
            assert_eq!(known.title.as_deref(), Some("Fix titles"));
        }
        now += RECHECK;
        known.ask(now, 1);
        known.answered(titled, "first", &stamped(&transcript));
        assert!(!known.due(now + RECHECK, 1), "answered");
    }

    /// The scan's own calls: a pass right after a failed ask queues no other.
    #[test]
    fn a_scan_after_a_failed_ask_asks_nothing() {
        vendetta_layers_testing::serve();
        vendetta_base::serving();
        let asks = std::cell::Cell::new(0);
        for _ in 0..3 {
            let paths = || {
                asks.set(asks.get() + 1);
                Vec::new()
            };
            assert_eq!(title("no-such-harness", "first", 1, paths), None);
            // Calls run in turn: this one after the ask.
            harness_link::within(Duration::from_secs(10), || ()).unwrap();
        }
        assert_eq!(asks.get(), 1);
    }
}
