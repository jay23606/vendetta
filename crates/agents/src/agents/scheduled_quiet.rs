//! Which agents' quiet turn a schedule started: a team update's reply is
//! routine, folded into its run by clients; a quiet schedule's is not.
//! Memory only; the team relay's own marks live in `relay`.

use std::collections::HashSet;
use std::sync::Mutex;

/// Most agents kept; past it the oldest marks are not needed, as a turn
/// they covered has long ended.
const MAX: usize = 1024;

static SCHEDULED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn marks<T>(change: impl FnOnce(&mut HashSet<String>) -> T) -> T {
    let mut held = SCHEDULED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    change(held.get_or_insert_with(HashSet::new))
}

/// The quiet turn about to start in `conversation` is a schedule's.
pub fn mark(conversation: &str) {
    marks(|set| {
        if set.len() >= MAX {
            set.clear();
        }
        set.insert(conversation.to_owned());
    });
}

/// The quiet turn about to start in `conversation` is a team update's.
pub fn clear(conversation: &str) {
    marks(|set| set.remove(conversation));
}

/// Sets `quiet_schedule` on each quiet agent whose turn a schedule started.
pub fn observe(agents: &mut [serde_json::Value]) {
    marks(|set| {
        for agent in agents {
            let scheduled = agent["quiet"] == true
                && agent["conversation_key"]
                    .as_str()
                    .is_some_and(|key| set.contains(key));
            if scheduled {
                agent["quiet_schedule"] = serde_json::json!(true);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_quiet_turn_a_schedule_started_says_so() {
        mark("sched");
        let mut agents = vec![
            json!({"conversation_key": "sched", "quiet": true}),
            json!({"conversation_key": "sched-loud", "quiet": false}),
            json!({"conversation_key": "update", "quiet": true}),
        ];
        mark("sched-loud");
        observe(&mut agents);
        assert_eq!(agents[0]["quiet_schedule"], true);
        assert!(agents[1].get("quiet_schedule").is_none(), "not quiet");
        assert!(agents[2].get("quiet_schedule").is_none(), "a team update's");
        // The next team update's turn is no schedule's.
        clear("sched");
        let mut again = vec![json!({"conversation_key": "sched", "quiet": true})];
        observe(&mut again);
        assert!(again[0].get("quiet_schedule").is_none());
    }
}
