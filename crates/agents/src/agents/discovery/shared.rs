//! Which conversation each client of a harness's shared background server
//! shows (`shared_server`), as its harness says. The harness is asked on the
//! `harness-calls` thread, never by the scan, which uses the last answer; a
//! client not known for certain is shown with no conversation.

use crate::agents::{harness::detect, harness_link, harness_plugins, hooks};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};
use vendetta_harness::{
    status::HookRecord,
    wire::{Client, ClientsQuery, Process, Shown},
};

/// How often a client that shows one certain conversation is asked about: it
/// may have been switched to another.
const SETTLED: Duration = Duration::from_secs(5);
/// How often one is that shows none yet, or none for certain.
const UNSETTLED: Duration = Duration::from_secs(2);
/// The shortest time between two asks, whatever changed.
const AGAIN: Duration = Duration::from_millis(500);
/// How long an answer stands while its harness does not answer again.
const STANDS: Duration = Duration::from_secs(15);

/// The detail of a client whose conversation is not known.
pub(super) const UNSURE: &str = "Which conversation it shows is not known yet";

/// What a scan knows of an agent's conversation from its harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Tie {
    /// It runs its conversation itself, or its harness shares no server.
    Own,
    /// Not asked yet: its own only when no server runs.
    Unasked,
    /// A client that shows this conversation.
    Shows(Shown),
    /// A client whose conversation is not certain.
    Unsure,
}

impl Tie {
    /// Whether a status record may speak for the agent.
    pub(super) fn admits(&self, record: &HookRecord) -> bool {
        match self {
            Self::Own | Self::Unasked => true,
            Self::Shows(shown) => record.session_id == shown.session_id,
            Self::Unsure => false,
        }
    }
}

/// What one harness last said, and of whom.
#[derive(Default)]
struct Known {
    query: ClientsQuery,
    /// By client; one of `query.clients` left out runs its own conversation.
    clients: HashMap<Process, Option<Shown>>,
    /// When it answered.
    answered: Option<Instant>,
    asking: bool,
    /// When it was last asked, and that in the records' time.
    asked: Option<Instant>,
    asked_ms: i64,
}

impl Known {
    fn tie(&self, client: &Process, now: Instant, alive: impl Fn(&Process) -> bool) -> Tie {
        let stands = self
            .answered
            .is_some_and(|at| now.saturating_duration_since(at) < STANDS);
        match self.clients.get(client) {
            Some(Some(shown)) if alive(&shown.server) => {
                if stands {
                    Tie::Shows(shown.clone())
                } else {
                    Tie::Unasked
                }
            }
            // A client never comes to run its conversation itself.
            Some(_) => Tie::Unsure,
            None if stands && self.query.clients.contains(client) => Tie::Own,
            None => Tie::Unasked,
        }
    }

    /// Whether to ask at `now` about `query`, whose clients' newest records
    /// were written at `recorded_ms`, for a conversation not known to be theirs.
    fn due(&self, query: &ClientsQuery, recorded_ms: i64, now: Instant) -> bool {
        let Some(asked) = self.asked else {
            return true;
        };
        let since = now.saturating_duration_since(asked);
        if self.asking || since < AGAIN {
            return false;
        }
        // With no server there is nothing new to learn until a record says so.
        if query.servers.is_empty() {
            return recorded_ms > self.asked_ms;
        }
        let settled = self.answered.is_some_and(|at| at >= asked)
            && self.clients.values().all(|shows| {
                shows
                    .as_ref()
                    .is_some_and(|shown| shown.transcript.is_some())
            });
        *query != self.query
            || recorded_ms > self.asked_ms
            || since >= if settled { SETTLED } else { UNSETTLED }
    }

    fn answered(&mut self, query: ClientsQuery, clients: Vec<Client>, now: Instant) {
        self.query = query;
        self.clients = clients
            .into_iter()
            .map(|client| (client.process, client.shows))
            .collect();
        self.answered = Some(now);
    }
}

vendetta_instance::instance_local! {
    static KNOWN: Mutex<BTreeMap<String, Known>> = Mutex::new(BTreeMap::new());
}

fn known<T>(read: impl FnOnce(&mut BTreeMap<String, Known>) -> T) -> T {
    read(
        &mut KNOWN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    )
}

/// What `client`, an agent of harness `id`, shows, by its last answer.
pub(super) fn tie(id: &str, client: &Process) -> Tie {
    known(|known| {
        known.get(id).map_or(Tie::Unasked, |known| {
            known.tie(client, Instant::now(), Process::alive)
        })
    })
}

/// What stands above `pid`, process `name`, when it is a shared server: the
/// client that shows the conversation the processes `below` it (nearest the
/// caller first) run for, or init when none certainly does. The server's own
/// parent is whichever client started it, or none once that one has quit.
/// None for any other process.
pub fn above_server(pid: u32, name: &str, below: &[u32]) -> Option<u32> {
    detect::named(name).filter(|harness| harness.declaration.detect.shared_server.is_some())?;
    let command_line = vendetta_protocol_rt::process::command_line(pid)?;
    let harness = detect::shared_server(name, &command_line)?;
    let server = harness.declaration.detect.shared_server.as_ref()?;
    let assigned = format!("{}=", server.session_variable);
    let session = below.iter().find_map(|pid| {
        vendetta_protocol_rt::process::environment(*pid)?
            .split(|byte| *byte == 0)
            .find_map(|entry| entry.strip_prefix(assigned.as_bytes()))
            .and_then(|id| std::str::from_utf8(id).ok())
            .map(str::to_owned)
    });
    let client = session.and_then(|session| client_of(harness.id().as_str(), &session));
    Some(client.unwrap_or(1))
}

/// The client that shows conversation `session_id` of harness `id`: as its
/// harness last said, or for one not asked about since it connected, as its
/// own hooks recorded.
fn client_of(id: &str, session_id: &str) -> Option<u32> {
    let clients: Vec<Process> = known(|known| {
        known
            .get(id)
            .into_iter()
            .flat_map(|known| known.query.clients.clone())
            .collect()
    });
    clients
        .into_iter()
        .filter(|client| client.alive())
        .find(
            |client| matches!(tie(id, client), Tie::Shows(shown) if shown.session_id == session_id),
        )
        .map(|client| client.pid)
        .or_else(|| {
            hooks::of_conversation(session_id)
                .into_iter()
                .filter(|hook| {
                    let client = Process {
                        pid: hook.pid,
                        start: hook.process_start.clone(),
                    };
                    hook.provider == id && tie(id, &client).admits(hook)
                })
                .max_by_key(|hook| hook.updated_ms)
                .map(|hook| hook.pid)
        })
}

/// Whether agent `pid` of harness `id` is a client whose conversation is not certain.
pub(super) fn unsure(id: &str, pid: u32) -> bool {
    let start = vendetta_protocol_rt::process::process_start(pid);
    tie(id, &Process { pid, start }) == Tie::Unsure
}

/// A scan's shared servers and clients of one harness.
#[derive(Default)]
pub(super) struct Scanned {
    pub(super) query: ClientsQuery,
    /// When the newest record was written of a conversation its agent is
    /// neither known to show nor holds open.
    pub(super) recorded_ms: i64,
}

/// Asks each harness what its clients show, when it is time to, while it has
/// a server running or an agent that a server may have left behind; forgets
/// any other.
pub(super) fn ask(scanned: BTreeMap<String, Scanned>) {
    if !vendetta_base::in_worker() {
        return;
    }
    let now = Instant::now();
    known(|known| {
        let shared = |scan: &Scanned| !scan.query.servers.is_empty() || scan.recorded_ms > 0;
        known.retain(|id, _| scanned.get(id).is_some_and(shared));
        for (id, mut scan) in scanned {
            if !shared(&scan) || scan.query.clients.is_empty() {
                continue;
            }
            scan.query.servers.sort();
            scan.query.clients.sort();
            let entry = known.entry(id.clone()).or_default();
            if !entry.due(&scan.query, scan.recorded_ms, now) {
                continue;
            }
            harness_plugins::wake(&id);
            entry.asked = Some(now);
            entry.asked_ms = chrono::Utc::now().timestamp_millis();
            entry.asking = harness_link::later(move || answer(&id, scan.query));
        }
    });
}

fn answer(id: &str, query: ClientsQuery) {
    let answer = harness_link::link(id).and_then(|link| link.get().clients(&query));
    known(|known| {
        let Some(known) = known.get_mut(id) else {
            return;
        };
        known.asking = false;
        if let Ok(clients) = answer {
            known.answered(query, clients, Instant::now());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32) -> Process {
        Process {
            pid,
            start: format!("start-{pid}"),
        }
    }

    fn shown(session_id: &str, transcript: bool) -> Shown {
        Shown {
            server: process(1),
            session_id: session_id.into(),
            transcript: transcript.then(|| format!("/t/rollout-{session_id}.jsonl").into()),
        }
    }

    fn query() -> ClientsQuery {
        ClientsQuery {
            servers: vec![process(1)],
            clients: vec![process(2), process(3), process(4)],
        }
    }

    /// Clients 2 and 3 of server 1, and 4, which runs its own conversation.
    fn known(now: Instant) -> Known {
        let mut known = Known {
            asked: Some(now),
            asked_ms: 1000,
            ..Known::default()
        };
        let client = |pid, shows| Client {
            process: process(pid),
            shows,
        };
        let clients = vec![client(2, Some(shown("a", true))), client(3, None)];
        known.answered(query(), clients, now);
        known
    }

    #[test]
    fn a_client_shows_its_own_conversation_and_never_a_guess() {
        let now = Instant::now();
        let known = known(now);
        let tie = |pid| known.tie(&process(pid), now, |_| true);
        assert_eq!(tie(2), Tie::Shows(shown("a", true)));
        assert_eq!(tie(3), Tie::Unsure);
        assert_eq!(tie(4), Tie::Own);
        assert_eq!(tie(5), Tie::Unasked, "started since");
    }

    /// A pid used again, a server that ended, and a harness that stopped
    /// answering leave no conversation behind.
    #[test]
    fn a_tie_ends_with_its_client_its_server_and_its_answer() {
        let now = Instant::now();
        let known = known(now);
        let reused = Process {
            pid: 2,
            start: "later".into(),
        };
        assert_eq!(known.tie(&reused, now, |_| true), Tie::Unasked);
        let later = now + STANDS;
        for at in [now, later] {
            assert_eq!(known.tie(&process(2), at, |_| false), Tie::Unsure);
            assert_eq!(known.tie(&process(3), at, |_| true), Tie::Unsure);
        }
        assert_eq!(known.tie(&process(2), later, |_| true), Tie::Unasked);
        assert_eq!(known.tie(&process(4), later, |_| true), Tie::Unasked);
    }

    #[test]
    fn a_harness_is_asked_when_something_changed_and_seldom_otherwise() {
        let now = Instant::now();
        let mut known = known(now);
        assert!(!known.due(&query(), 0, now + UNSETTLED - AGAIN));
        assert!(
            known.due(&query(), 0, now + UNSETTLED),
            "one is not certain"
        );
        known.clients.remove(&process(3));
        assert!(!known.due(&query(), 0, now + UNSETTLED));
        assert!(
            known.due(&query(), 0, now + SETTLED),
            "a switch in a client"
        );
        assert!(!known.due(&query(), 1000, now + AGAIN));
        assert!(
            known.due(&query(), 1001, now + AGAIN),
            "a record of a conversation not known"
        );
        let mut started = query();
        started.clients.push(process(9));
        assert!(!known.due(&started, 0, now), "just asked");
        assert!(known.due(&started, 0, now + AGAIN));
        let left = ClientsQuery {
            servers: Vec::new(),
            ..query()
        };
        assert!(!known.due(&left, 1000, now + SETTLED), "its server ended");
        assert!(known.due(&left, 1001, now + AGAIN));
        known.asking = true;
        assert!(!known.due(&started, 1001, now + SETTLED));
    }
}
