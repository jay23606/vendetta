//! Model switches still under way when their caller was answered: Claude's
//! hooks take their time, or it asks the person first. Each is followed
//! through its bridge until it is over, and the launch a restore repeats
//! takes the model once the agent runs on it; one refused changes nothing.
//! Kept in memory: a worker that restarts meanwhile saves none.

use crate::agents::{discovery::Agent, harnesses::Choice, interactive, launch};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use vendetta_harness::native::{ModelSwitch, SwitchState};

/// How long one is followed: its question may wait for the person.
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// A switch to follow, one per agent process: the newest.
#[derive(Clone)]
pub struct Switch {
    pub agent: Agent,
    /// The agent's process start.
    pub start: String,
    /// The bridge's command id.
    pub command: String,
    pub model: String,
    pub server: String,
    pub pane_pid: u32,
    pub pane_start: String,
}

vendetta_instance::instance_local! {
    static FOLLOWED: Mutex<Vec<(Instant, Switch)>> = Mutex::new(Vec::new());
}

fn followed() -> std::sync::MutexGuard<'static, Vec<(Instant, Switch)>> {
    FOLLOWED.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub fn follow(switch: Switch) {
    forget(switch.agent.pid);
    followed().push((Instant::now(), switch));
}

/// Drops the agent's followed switch: a later choice is its model.
pub fn forget(pid: u32) {
    followed().retain(|(_, switch)| switch.agent.pid != pid);
}

/// Looks once at each followed switch, and saves the model of one that took.
pub fn refresh() {
    let now = followed().clone();
    for (at, switch) in now {
        let took = if crate::agents::discovery::process_start(switch.agent.pid) != switch.start
            || at.elapsed() > KEPT
        {
            Some(false)
        } else {
            interactive::inspect(&switch.agent, &switch.start)
                .ok()
                .flatten()
                .and_then(|inspection| over(inspection.switch.as_ref(), &switch.command))
        };
        let Some(took) = took else { continue };
        // Only the one looked at: a choice made meanwhile replaced it.
        let mut held = followed();
        let count = held.len();
        held.retain(|(_, other)| other.command != switch.command);
        if held.len() == count || !took {
            continue;
        }
        let saved = launch::rechoose(
            &switch.server,
            switch.pane_pid,
            &switch.pane_start,
            &switch.agent.provider,
            &switch.agent.session_id,
            &Choice {
                model: Some(switch.model),
                effort: None,
            },
        );
        drop(held);
        if let Err(error) = saved {
            eprintln!("Saved launch not updated: {error:#}");
        }
    }
}

/// Whether the switch `command` changed the model, once it is over.
fn over(newest: Option<&ModelSwitch>, command: &str) -> Option<bool> {
    let switch = newest.filter(|switch| switch.id == command)?;
    match switch.state {
        SwitchState::Running => None,
        SwitchState::Changed => Some(true),
        SwitchState::Kept => Some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_is_over_by_its_own_word_alone() {
        let newest = |id: &str, state| {
            over(
                Some(&ModelSwitch {
                    id: id.into(),
                    state,
                }),
                "mine",
            )
        };
        assert_eq!(over(None, "mine"), None);
        // Held behind another, it has not begun.
        assert_eq!(newest("another", SwitchState::Changed), None);
        assert_eq!(newest("mine", SwitchState::Running), None);
        assert_eq!(newest("mine", SwitchState::Kept), Some(false));
        assert_eq!(newest("mine", SwitchState::Changed), Some(true));
    }
}
