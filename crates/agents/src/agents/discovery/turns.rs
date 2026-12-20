//! When each agent's running turn began, as the worker saw it: one map for
//! every discovery, so a client opening a chat mid-turn, reconnecting, or
//! relaunched reads the same start, never its own first sight of the turn.
use super::Signal;
use std::{collections::HashMap, ops::Not, sync::Mutex};
use vendetta_protocol::State;

/// An agent's pid, process start, and conversation.
pub(super) type Key = (u32, String, String);

/// The most turns kept before exited agents' are dropped.
const LIMIT: usize = 512;

vendetta_instance::instance_local! {
    static TURNS: Mutex<Option<HashMap<Key, (i64, Option<String>)>>> = Mutex::new(None);
}

vendetta_instance::instance_local! {
    /// The turn id and start of each turn a brief idle ended: the same id
    /// running again is that turn resuming, not a new one.
    static ENDED: Mutex<Option<HashMap<Key, (String, i64)>>> = Mutex::new(None);
}

/// When the turn `signal` runs began, while it runs one: not while it runs
/// only for background work its ended turn left, which says when that ended.
pub(super) fn started(key: Key, signal: &Signal, now: i64) -> Option<i64> {
    let mut turns = TURNS.lock().unwrap();
    let turns = turns.get_or_insert_with(HashMap::new);
    // A new turn id while running is a new turn, with no idle between: its
    // start is its first record's time.
    let mut known = turns
        .get(&key)
        .filter(|(_, id)| renewed(id.as_deref(), signal).not())
        .map(|(at, _)| *at);
    let mut ended = ENDED.lock().unwrap();
    let ended = ended.get_or_insert_with(HashMap::new);
    if known.is_none()
        && signal.state == State::Running
        && signal.background.is_none()
        && let Some(id) = signal.turn.as_deref()
        && let Some((was, at)) = ended.remove(&key)
        && was == id
    {
        known = Some(at);
    }
    let id = signal
        .turn
        .clone()
        .or_else(|| turns.get(&key).and_then(|(_, id)| id.clone()));
    let (kept, shown) = step(known, signal, now);
    match kept {
        Some(at) => {
            turns.insert(key, (at, id));
        }
        None => {
            // A turn with an id that idles may resume under it.
            if let Some((at, Some(id))) = turns.remove(&key) {
                ended.insert(key, (id, at));
            }
        }
    }
    if ended.len() > LIMIT {
        ended.retain(|(pid, start, _), _| !crate::agents::history::process_exited(*pid, start));
    }
    if turns.len() > LIMIT {
        turns.retain(|(pid, start, _), _| !crate::agents::history::process_exited(*pid, start));
    }
    shown
}

/// A running record names another turn than the one kept.
fn renewed(kept: Option<&str>, signal: &Signal) -> bool {
    signal.state == State::Running
        && signal.background.is_none()
        && matches!((kept, signal.turn.as_deref()), (Some(was), Some(now)) if was != now)
}

/// The turn start kept after `signal`, and the one shown with it, given the
/// one `known` before. A turn first seen running (a worker restarted
/// mid-turn) began when its record's state last changed; an approval, a
/// question, or a bridge gone quiet pauses it, never restarts it.
pub(super) fn step(known: Option<i64>, signal: &Signal, now: i64) -> (Option<i64>, Option<i64>) {
    match signal.state {
        State::Running if signal.background.is_none() => {
            let at = known.unwrap_or(if signal.updated_ms > 0 {
                signal.updated_ms.min(now)
            } else {
                now
            });
            (Some(at), Some(at))
        }
        State::Approval | State::Unknown => (known, None),
        State::Input if signal.question_pending => (known, None),
        _ => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vendetta_protocol::agent::BackgroundWork;

    fn signal(state: State, updated_ms: i64) -> Signal {
        Signal {
            state,
            updated_ms,
            ..Signal::default()
        }
    }

    #[test]
    fn a_turn_keeps_its_start_until_it_ends() {
        let now = 10_000;
        // First seen mid-turn: its record's time, never the moment it was seen.
        let (kept, shown) = step(None, &signal(State::Running, 4_000), now);
        assert_eq!((kept, shown), (Some(4_000), Some(4_000)));
        // Republished with a later record time (a tool, a background job): kept.
        assert_eq!(
            step(kept, &signal(State::Running, 9_000), now),
            (Some(4_000), Some(4_000))
        );
        // An approval or a question pauses it; running again keeps the start.
        let (paused, shown) = step(kept, &signal(State::Approval, 6_000), now);
        assert_eq!((paused, shown), (Some(4_000), None));
        let asked = Signal {
            question_pending: true,
            ..signal(State::Input, 6_000)
        };
        assert_eq!(step(paused, &asked, now), (Some(4_000), None));
        assert_eq!(
            step(paused, &signal(State::Unknown, 6_000), now),
            (Some(4_000), None)
        );
        assert_eq!(
            step(paused, &signal(State::Running, 7_000), now),
            (Some(4_000), Some(4_000))
        );
        // Ended: the next turn starts afresh.
        assert_eq!(step(kept, &signal(State::Idle, 8_000), now), (None, None));
        assert_eq!(step(kept, &signal(State::Input, 8_000), now), (None, None));
        assert_eq!(
            step(None, &signal(State::Running, 9_500), now),
            (Some(9_500), Some(9_500))
        );
        // A record not yet timed, or from the future: now at the latest.
        assert_eq!(
            step(None, &signal(State::Running, 0), now),
            (Some(now), Some(now))
        );
        assert_eq!(
            step(None, &signal(State::Running, now + 5), now),
            (Some(now), Some(now))
        );
    }

    #[test]
    fn background_work_ends_the_turn() {
        // Running only for background work its ended turn left: no turn start,
        // and the turn its work wakes starts afresh.
        let background = Signal {
            background: Some(BackgroundWork {
                jobs: 1,
                since_ms: 5_000,
            }),
            ..signal(State::Running, 5_000)
        };
        assert_eq!(step(Some(1_000), &background, 6_000), (None, None));
        assert_eq!(
            step(None, &signal(State::Running, 7_000), 8_000),
            (Some(7_000), Some(7_000))
        );
    }

    #[test]
    fn the_shared_map_keeps_a_turn_across_discoveries() {
        let key: Key = (u32::MAX - 7, "start".into(), "turns-test".into());
        assert_eq!(
            started(key.clone(), &signal(State::Running, 2_000), 3_000),
            Some(2_000)
        );
        assert_eq!(
            started(key.clone(), &signal(State::Running, 2_900), 3_000),
            Some(2_000)
        );
        assert_eq!(
            started(key.clone(), &signal(State::Idle, 3_000), 3_100),
            None
        );
        assert_eq!(
            started(key, &signal(State::Running, 3_200), 3_300),
            Some(3_200)
        );
    }

    #[test]
    fn a_new_turn_id_while_running_starts_a_new_turn_with_no_idle_between() {
        let key: Key = (u32::MAX - 8, "start".into(), "turns-test-id".into());
        let turn = |state, updated_ms, id: &str| Signal {
            turn: Some(id.into()),
            ..signal(state, updated_ms)
        };
        assert_eq!(
            started(key.clone(), &turn(State::Running, 1_000, "a"), 1_100),
            Some(1_000)
        );
        // Republished in the same turn: kept.
        assert_eq!(
            started(key.clone(), &turn(State::Running, 1_050, "a"), 1_100),
            Some(1_000)
        );
        // A record with no id (another event) keeps it too.
        assert_eq!(
            started(key.clone(), &signal(State::Running, 1_060), 1_100),
            Some(1_000)
        );
        // Another id: a new turn, from its first record.
        assert_eq!(
            started(key.clone(), &turn(State::Running, 2_000, "b"), 2_100),
            Some(2_000)
        );
        assert_eq!(
            started(key, &turn(State::Approval, 2_500, "b"), 2_600),
            None
        );
    }

    #[test]
    fn a_turn_idling_briefly_resumes_with_its_start_under_the_same_id() {
        let key: Key = (u32::MAX - 9, "start".into(), "turns-test-idle".into());
        let turn = |state, updated_ms, id: &str| Signal {
            turn: Some(id.into()),
            ..signal(state, updated_ms)
        };
        assert_eq!(
            started(key.clone(), &turn(State::Running, 1_000, "a"), 1_100),
            Some(1_000)
        );
        assert_eq!(
            started(key.clone(), &turn(State::Idle, 1_500, "a"), 1_600),
            None
        );
        // The same turn running again keeps its start.
        assert_eq!(
            started(key.clone(), &turn(State::Running, 1_700, "a"), 1_800),
            Some(1_000)
        );
        // Another id after an idle is a new turn.
        assert_eq!(
            started(key.clone(), &turn(State::Idle, 2_000, "a"), 2_100),
            None
        );
        assert_eq!(
            started(key, &turn(State::Running, 2_200, "b"), 2_300),
            Some(2_200)
        );
    }
}
