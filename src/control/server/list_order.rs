//! The `list_order` event: the list recomputed once what it reads changed,
//! published only when it differs from the last.

use super::{FILE_TICK, Hub};
use serde_json::json;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// How long after a failed read the list is read again.
const RETRY: Duration = Duration::from_secs(2);
use vendetta_protocol::Event;
use vendetta_protocol::rpc::teams::ListOrder;

/// The list last published, and which of its readings changed since.
pub(super) struct ListState {
    last: Option<ListOrder>,
    agents: bool,
    history: bool,
    other: bool,
}

impl Default for ListState {
    /// Nothing read yet: everything to read.
    fn default() -> Self {
        Self {
            last: None,
            agents: true,
            history: true,
            other: true,
        }
    }
}

impl ListState {
    /// Notes what `event` says changed.
    pub(super) fn heard(&mut self, event: &Event) {
        match event {
            Event::Agents => self.agents = true,
            Event::History => self.history = true,
            Event::Teams | Event::Order | Event::Pins | Event::ProjectFiles => self.other = true,
            _ => {}
        }
    }

    /// Whether the listings to read again changed, `(agents, history)`, or
    /// `None` when nothing did; clears them.
    fn take(&mut self) -> Option<(bool, bool)> {
        let changed = (self.agents, self.history);
        let any = self.agents || self.history || self.other;
        (self.agents, self.history, self.other) = (false, false, false);
        any.then_some(changed)
    }
}

impl Hub {
    /// Keeps `list`, telling subscribers when it differs from the last.
    pub(super) fn list_order(&mut self, list: ListOrder) {
        if self.list.last.as_ref() != Some(&list) {
            self.list.last = Some(list);
            self.publish(&Event::ListOrder);
        }
    }
}

/// Recomputes the list after a change it reads, at most every tick, while
/// anyone listens: the listings that changed read again, the rest as last
/// read.
pub(super) fn list_loop(tmux_socket: &std::path::Path, hub: &Mutex<Hub>, stop: &AtomicBool) {
    let heartbeat = vendetta_protocol::Heartbeat::new("List order", Duration::from_secs(120));
    let mut control = None;
    let (mut agents, mut history) = (Vec::new(), Vec::new());
    // After a failed read, when to read again.
    let mut retry: Option<Instant> = None;
    while !stop.load(Ordering::Acquire) {
        heartbeat.beat();
        thread::sleep(FILE_TICK);
        if retry.is_some_and(|at| Instant::now() < at) {
            continue;
        }
        retry = None;
        let changed = {
            let mut hub = hub.lock().unwrap();
            if !hub.active() {
                hub.list = ListState::default();
                continue;
            }
            hub.list.take()
        };
        let Some((agents_changed, history_changed)) = changed else {
            continue;
        };
        if control.is_none() {
            let scans = hub.lock().unwrap().scans.clone();
            control = vendetta_agents::terminals::terminal::open(Some(tmux_socket.to_path_buf()))
                .ok()
                .map(|host| crate::control::methods::Control::new(host).sharing_scans(scans));
        }
        let Some(control) = control.as_mut() else {
            continue;
        };
        let mut read =
            |method: &str, args, field: &str, into: &mut Vec<serde_json::Value>| match control
                .call(method, args)
            {
                Ok(mut listing) => {
                    *into = serde_json::from_value(listing[field].take()).unwrap_or_default();
                    true
                }
                Err(error) => {
                    eprintln!("List order: {method}: {error:#}");
                    false
                }
            };
        let read_agents = !agents_changed || read("list_agents", json!({}), "agents", &mut agents);
        let read_history = !history_changed
            || read(
                "list_history",
                json!({"limit": 2000}),
                "entries",
                &mut history,
            );
        if !(read_agents && read_history) {
            // Read again a while later.
            {
                let mut hub = hub.lock().unwrap();
                hub.list.agents |= !read_agents;
                hub.list.history |= !read_history;
            }
            retry = Some(Instant::now() + RETRY);
            continue;
        }
        let list = crate::control::methods::list_order_of(&agents, &history);
        hub.lock().unwrap().list_order(list);
    }
}
