//! Which conversation each client of a harness's shared background server
//! shows (`shared_server`), as its harness says. Each server is asked about on
//! a thread of its own, never by the scan, which uses the last answer; a
//! client not known for certain is shown with no conversation.

use crate::agents::{harness::detect, harness_link, harness_plugins, hooks, stopping};
use crate::terminals::terminal::{Pane, Terminal};
use anyhow::Result;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};
use vendetta_harness::{
    status::HookRecord,
    wire::{Clients, ClientsQuery, Process, SharedPrompt, SharedTurn, Shown, Took, Viewer},
};

/// The shortest time between two asks of one server, whatever changed.
const AGAIN: Duration = Duration::from_millis(500);
/// The shortest while records say something of a conversation no client is
/// known to show.
const RECORDED: Duration = Duration::from_secs(2);
/// How often a client left unknown is asked about again after something
/// changed, twice as long after each time.
const RETRIES: u32 = 3;
/// How long after a failed ask the next one goes, twice as long after each
/// time, and the longest.
const FAILED: Duration = Duration::from_secs(2);
const FAILING: Duration = Duration::from_secs(60);

/// The detail of a client whose conversation is not known.
pub(super) const UNSURE: &str = "Which conversation it shows is not known";

/// What a scan knows of an agent's conversation from its harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Tie {
    /// It runs its conversation itself, or its harness shares no server.
    Own,
    /// Not asked yet: its own only when no server runs.
    Unasked,
    /// A client that shows this conversation, which the server runs.
    Shows(Process, Shown),
    /// A client whose conversation is not certain.
    Unsure,
}

/// A client's title, none where it cannot be read.
type Title = Option<String>;

/// The lines from the end of a client's screen its harness is given.
const LAST_LINES: usize = 6;

/// What is known of one server's clients.
#[derive(Default)]
struct Server {
    /// Every agent it was last asked about, with the title it had.
    asked_of: HashMap<Process, Title>,
    /// What its clients show, and by which title.
    shows: HashMap<Process, (Title, Option<Shown>)>,
    /// The folder whose change asks again, as it was before the last ask.
    watch: Option<(PathBuf, Option<SystemTime>)>,
    asking: bool,
    /// When it was last asked, and that in the records' time.
    asked: Option<Instant>,
    asked_ms: i64,
    /// Asks for clients left unknown since something changed.
    retries: u32,
    /// Asks that failed one after the other.
    failures: u32,
}

/// What a scan saw of one server's agents.
struct Seen {
    titles: HashMap<Process, Title>,
    /// When the newest record was written of a conversation no client is
    /// known to show, with its transcript.
    recorded_ms: i64,
    /// When the watched folder last changed.
    changed: Option<SystemTime>,
}

impl Server {
    /// Whether something changed since it was last asked.
    fn changed(&self, seen: &Seen) -> bool {
        self.asked.is_none()
            || self
                .watch
                .as_ref()
                .is_some_and(|(_, was)| *was != seen.changed)
            || seen
                .titles
                .iter()
                .any(|(client, title)| self.asked_of.get(client) != Some(title))
    }

    /// Whether to ask it at `now`.
    fn due(&self, seen: &Seen, now: Instant) -> bool {
        let Some(asked) = self.asked else {
            return true;
        };
        let since = now.saturating_duration_since(asked);
        if self.asking || since < AGAIN {
            return false;
        }
        if self.failures > 0 {
            return since >= (FAILED * (1 << (self.failures - 1).min(8))).min(FAILING);
        }
        if self.changed(seen) {
            return true;
        }
        let mut shows = self.shows.values().map(|(_, shown)| shown.as_ref());
        let unknown = shows.clone().any(|shown| shown.is_none());
        let unwritten = shows.any(|shown| shown.is_some_and(|shown| shown.transcript.is_none()));
        (unknown && self.retries < RETRIES && since >= Duration::from_secs(1 << self.retries))
            || ((unknown || unwritten) && seen.recorded_ms > self.asked_ms && since >= RECORDED)
    }

    /// Takes `answer` about the agents and titles in `asked_of`. While it
    /// does not answer, a client shows what it did as long as it says so.
    fn answered(&mut self, asked_of: HashMap<Process, Title>, answer: Result<Clients>) {
        self.asking = false;
        let answer = match answer {
            Ok(answer) if !answer.silent => {
                self.failures = 0;
                self.shows = answer
                    .clients
                    .into_iter()
                    .map(|client| {
                        let title = asked_of.get(&client.process).cloned().flatten();
                        (client.process, (title, client.shows))
                    })
                    .collect();
                // A folder first named now may have changed since: asked once more.
                let was = self.watch.take();
                self.watch = answer.watch.map(|path| {
                    let was = was.filter(|(known, _)| *known == path);
                    let stamp = was.and_then(|(_, stamp)| stamp);
                    (path, stamp)
                });
                self.asked_of = asked_of;
                return;
            }
            Ok(silent) => {
                self.asked_of = asked_of.clone();
                silent
            }
            Err(_) => Clients::default(),
        };
        self.failures += 1;
        for client in answer.clients {
            self.shows.entry(client.process).or_default();
        }
        self.unsay(&asked_of);
    }

    /// Forgets what a client showed that is titled otherwise in `titles`.
    fn unsay(&mut self, titles: &HashMap<Process, Title>) {
        for (client, (by, shown)) in &mut self.shows {
            if titles.get(client).is_some_and(|title| title != by) {
                *shown = None;
            }
        }
    }
}

/// Every server known, by its harness and its process.
#[derive(Default)]
struct Known {
    servers: BTreeMap<(String, Process), Server>,
    /// Every process that ever was a client: it never comes to run its
    /// conversation itself.
    clients: HashSet<Process>,
    /// How the scan's asks read a client's screen.
    looks: Option<Arc<dyn Looks + Send + Sync>>,
}

impl Known {
    fn of<'k>(&'k self, id: &'k str) -> impl Iterator<Item = (&'k Process, &'k Server)> {
        self.servers
            .iter()
            .filter(move |((harness, _), _)| harness == id)
            .map(|((_, server), known)| (server, known))
    }

    fn tie(&self, id: &str, client: &Process, alive: impl Fn(&Process) -> bool) -> Tie {
        for (server, known) in self.of(id) {
            if let Some((_, shown)) = known.shows.get(client) {
                return match shown {
                    Some(shown) if alive(server) => Tie::Shows(server.clone(), shown.clone()),
                    _ => Tie::Unsure,
                };
            }
        }
        if self.clients.contains(client) {
            return Tie::Unsure;
        }
        let mut servers = self.of(id).peekable();
        let asked = |known: &Server| known.asked_of.contains_key(client);
        if servers.peek().is_some() && servers.all(|(_, known)| asked(known)) {
            Tie::Own
        } else {
            Tie::Unasked
        }
    }
}

vendetta_instance::instance_local! {
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
}

fn known<T>(read: impl FnOnce(&mut Known) -> T) -> T {
    let mut known = KNOWN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    read(known.get_or_insert_with(Known::default))
}

/// Has the scan's asks read screens through `looks` from now on.
pub fn look_through(looks: Arc<dyn Looks + Send + Sync>) {
    known(|known| known.looks = Some(looks));
}

/// What `clients`, each with its title and its pane, show of what `server` of
/// harness `id` runs, asked now. The screen of one whose title alone does not
/// settle it is read, and it is asked about once more.
fn asked(
    id: &str,
    server: &Process,
    clients: &[(Process, Title, Option<Pane>)],
    screen: &dyn Fn(&Pane) -> Option<String>,
) -> Result<Clients> {
    let link = harness_link::link(id)?;
    let ask = |clients| {
        link.get().clients(&ClientsQuery {
            server: server.clone(),
            clients,
        })
    };
    let viewers: Vec<Viewer> = known(|known| {
        let shows = known.servers.get(&(id.to_owned(), server.clone()));
        let shows = shows.map(|server| &server.shows);
        let viewer = |(process, title, _): &(Process, Title, Option<Pane>)| Viewer {
            process: process.clone(),
            title: title.clone(),
            known: shows
                .and_then(|shows| shows.get(process))
                .filter(|(by, _)| by == title)
                .and_then(|(_, shown)| Some(shown.as_ref()?.session_id.clone())),
            screen: None,
        };
        clients.iter().map(viewer).collect()
    });
    let mut answer = ask(viewers.clone())?;
    let mut read: Vec<Viewer> = viewers
        .into_iter()
        .filter(|viewer| {
            let mut its = answer.clients.iter();
            its.any(|client| client.look && client.process == viewer.process)
        })
        .collect();
    for viewer in &mut read {
        let its = clients.iter().find(|(one, ..)| *one == viewer.process);
        let text = its.and_then(|(_, _, pane)| screen(pane.as_ref()?));
        viewer.screen = text.map(|text| {
            let lines = text.lines().filter(|line| !line.trim().is_empty());
            let lines: Vec<&str> = lines.collect();
            lines[lines.len().saturating_sub(LAST_LINES)..].join("\n")
        });
    }
    read.retain(|viewer| viewer.screen.is_some());
    if !read.is_empty() {
        let again = ask(read)?;
        answer.silent |= again.silent;
        for client in again.clients {
            let mut its = answer.clients.iter_mut();
            if let Some(one) = its.find(|one| one.process == client.process) {
                *one = client;
            }
        }
    }
    Ok(answer)
}

/// What `client`, an agent of harness `id`, shows, by its server's last answer.
pub(super) fn tie(id: &str, client: &Process) -> Tie {
    known(|known| known.tie(id, client, Process::alive))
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
    // The server gave it to the process it started; what that one runs may
    // name any other. One that replaced itself with such a command cannot be
    // told: nothing else the server gives a process names its conversation.
    let session = below.iter().rev().find_map(|pid| {
        vendetta_protocol_rt::process::environment(*pid)?
            .split(|byte| *byte == 0)
            .find_map(|entry| entry.strip_prefix(assigned.as_bytes()))
            .and_then(|id| std::str::from_utf8(id).ok())
            .map(str::to_owned)
    });
    let client = session.and_then(|session| {
        let showing = showing(harness.id().as_str(), &session);
        showing.first().map(|client| client.pid)
    });
    Some(client.unwrap_or(1))
}

/// The live clients that show conversation `session_id` of harness `id`,
/// listed or not (one in another tmux server is not): those its harness last
/// named, then those not asked about yet whose own hooks recorded it, the
/// newest first.
pub(super) fn showing(id: &str, session_id: &str) -> Vec<Process> {
    let shows = |(_, shown): &(Title, Option<Shown>)| {
        shown
            .as_ref()
            .is_some_and(|shown| shown.session_id == session_id)
    };
    let mut showing: Vec<Process> = known(|known| {
        known
            .of(id)
            .flat_map(|(_, server)| &server.shows)
            .filter(|(client, shown)| shows(shown) && client.alive())
            .map(|(client, _)| client.clone())
            .collect()
    });
    showing.sort();
    let mut records = hooks::of_conversation(session_id);
    records.sort_by_key(|hook| std::cmp::Reverse(hook.updated_ms));
    for hook in records {
        let client = Process {
            pid: hook.pid,
            start: hook.process_start.clone(),
        };
        if hook.provider == id && !showing.contains(&client) && tie(id, &client) == Tie::Unasked {
            showing.push(client);
        }
    }
    showing
}

/// Agent `pid`, running now.
fn running(pid: u32) -> Process {
    let start = vendetta_protocol_rt::process::process_start(pid);
    Process { pid, start }
}

/// Whether agent `pid` of harness `id` is a client whose conversation is not
/// certain.
pub fn conversation_unknown(id: &str, pid: u32) -> bool {
    shares(id) && tie(id, &running(pid)) == Tie::Unsure
}

/// Whether harness `id`'s agents may share a server.
fn shares(id: &str) -> bool {
    vendetta_base::harnesses::get(id)
        .is_some_and(|harness| harness.declaration.detect.shared_server.is_some())
}

/// What is read of the terminals that show agents.
pub trait Looks {
    fn panes(&self) -> Vec<Pane>;
    /// The text `pane` shows.
    fn screen(&self, pane: &Pane) -> Option<String>;
}

impl<T: Terminal + ?Sized> Looks for T {
    fn panes(&self) -> Vec<Pane> {
        Terminal::panes(self).unwrap_or_default()
    }

    fn screen(&self, pane: &Pane) -> Option<String> {
        self.capture(pane, 0).ok()
    }
}

/// Where the conversation an agent shows runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runs {
    /// In the agent's own process.
    Itself,
    /// In a server its harness's terminals share, as `session_id`.
    Shared { server: Process, session_id: String },
}

/// Where conversation `session_id` (empty: one with no transcript yet) of
/// agent `pid` of harness `id` runs, while the agent's terminal in `host`
/// still shows it, asked of its server now; none once it may show another.
pub fn still_shows(
    id: &str,
    pid: u32,
    host: &(impl Looks + ?Sized),
    session_id: &str,
) -> Option<Runs> {
    if !shares(id) {
        return Some(Runs::Itself);
    }
    let client = running(pid);
    let (servers, tie) = known(|known| {
        let its = |(_, server): &(&Process, &Server)| server.shows.contains_key(&client);
        let its: Vec<Process> = known
            .of(id)
            .filter(its)
            .map(|(one, _)| one.clone())
            .collect();
        let all = || known.of(id).map(|(one, _)| one.clone()).collect();
        let servers = if its.is_empty() { all() } else { its };
        (servers, known.tie(id, &client, Process::alive))
    });
    let was = match &tie {
        Tie::Own => return Some(Runs::Itself),
        Tie::Shows(_, shown) if session_id.is_empty() => &shown.session_id,
        _ => session_id,
    };
    let pane = (!servers.is_empty())
        .then(|| pane_of(pid, &host.panes()))
        .flatten();
    let title = pane.as_ref().and_then(|pane| title(id, pane));
    let client = [(client, title, pane)];
    for server in servers {
        let answer = asked(id, &server, &client, &|pane| host.screen(pane));
        if let Some(its) = answer.ok()?.clients.into_iter().next() {
            let session_id = its.shows?.session_id;
            return (session_id == was).then_some(Runs::Shared { server, session_id });
        }
    }
    // No server's client, or its server is gone.
    (tie == Tie::Unasked).then_some(Runs::Itself)
}

/// The one of `panes` that agent `pid` runs in.
fn pane_of(pid: u32, panes: &[Pane]) -> Option<Pane> {
    let lineage = super::lineage(pid);
    let mut its = lineage.iter();
    its.find_map(|pid| panes.iter().find(|pane| pane.pid == *pid).cloned())
}

/// The title an agent of harness `id` set on `pane`, none where that cannot
/// be read.
pub(super) fn title(id: &str, pane: &Pane) -> Title {
    (!pane.title_fixed)
        .then(|| steady(id, &pane.title))
        .flatten()
}

/// Gives `text` to conversation `session_id` of harness `id`, which its
/// shared `server` runs, whatever its terminals show by now.
pub fn prompt(id: &str, server: &Process, session_id: &str, text: &str) -> Result<Took> {
    harness_link::link(id)?.get().prompt(&SharedPrompt {
        server: server.clone(),
        session_id: session_id.into(),
        text: text.into(),
    })
}

/// The title a harness's program set on a pane titled `terminal`, without
/// what its declaration takes off and with one spinner frame for all; none
/// while it has set none.
fn steady(id: &str, terminal: &str) -> Option<String> {
    let title = crate::agents::titles::terminal(terminal);
    let steps = &vendetta_base::harnesses::get(id)?.declaration.pane_title;
    let title = steps.stripped(title);
    let frame = |c: char| ('\u{2800}'..='\u{28ff}').contains(&c);
    (!title.is_empty()).then(|| title.replace(frame, "\u{2800}"))
}

/// How the turn of a closing agent goes on in the server it shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// It ended, or none ran.
    Yes,
    /// Another terminal shows the conversation, which goes on there.
    ShownElsewhere,
    /// Which conversation the agent showed is not known.
    Unknown,
    /// The server did not end it.
    Refused,
}

impl Ended {
    /// What the owner is told of work that goes on, or may, after the agent,
    /// which was not `idle`.
    pub fn continues(self, idle: bool) -> Option<&'static str> {
        match self {
            Self::Yes => None,
            Self::ShownElsewhere if idle => None,
            Self::ShownElsewhere => Some(
                "Another terminal has this conversation open, or may have, so its turn goes on there.",
            ),
            Self::Unknown => Some(
                "Which conversation it showed is not known, so a turn it left running goes on in the background.",
            ),
            Self::Refused => Some(
                "Its background server did not end its turn, which may go on in the background.",
            ),
        }
    }
}

/// Ends what the conversation that `client` of harness `id` shows runs in the
/// server it shares, before `client` is stopped, unless it goes on elsewhere
/// ([`stopping::goes_on`]). None for an agent that runs its own.
pub(crate) fn end_conversation(id: &str, client: &Process) -> Option<Ended> {
    if !shares(id) {
        return None;
    }
    let (server, shown) = match tie(id, client) {
        Tie::Own => return None,
        Tie::Unasked => return known(|known| known.of(id).next().map(|_| Ended::Unknown)),
        Tie::Unsure => return Some(Ended::Unknown),
        Tie::Shows(server, shown) => (server, shown),
    };
    let mut showing = showing(id, &shown.session_id);
    // One not known may show it too.
    showing.extend(known(|known| {
        let unknown = |(_, shows): &(&Process, &(Title, Option<Shown>))| shows.1.is_none();
        let its = known.of(id).filter(|(of, _)| **of == server);
        its.flat_map(|(_, one)| one.shows.iter().filter(unknown))
            .map(|(other, _)| other.clone())
            .collect::<Vec<_>>()
    }));
    if stopping::goes_on(client, &showing) {
        return Some(Ended::ShownElsewhere);
    }
    Some(match end_turn(id, server, shown.session_id, true) {
        Ok(()) => Ended::Yes,
        Err(error) => {
            eprintln!(
                "vendetta: ending a turn of {id} {} failed: {error:#}",
                client.pid
            );
            Ended::Refused
        }
    })
}

/// Ends the turn of conversation `session_id` of harness `id`, which its
/// shared `server` runs, and with `all` everything it runs there.
pub fn end_turn(id: &str, server: Process, session_id: String, all: bool) -> Result<()> {
    harness_link::link(id)?.get().end_turn(&SharedTurn {
        server,
        session_id,
        all,
    })
}

/// A scan's shared servers and agents of one harness.
#[derive(Default)]
pub(super) struct Scanned {
    pub(super) servers: Vec<Process>,
    /// Its agents, each with its pane, where one was read.
    pub(super) agents: Vec<(Process, Option<Pane>)>,
}

/// Asks each harness what the clients of each of its servers show, when
/// something changed; forgets the servers that ended.
pub(super) fn ask(scanned: BTreeMap<String, Scanned>, records: &HashMap<u32, Vec<HookRecord>>) {
    if !vendetta_base::in_worker() {
        return;
    }
    let now = Instant::now();
    known(|known| {
        known
            .servers
            .retain(|(_, server), known| known.asking || server.alive());
        let seen: HashSet<&Process> = scanned
            .values()
            .flat_map(|scan| scan.agents.iter().map(|(agent, _)| agent))
            .collect();
        known
            .clients
            .retain(|client| seen.contains(client) || client.alive());
        for (id, scan) in &scanned {
            for server in &scan.servers {
                // Another server's client is not this one's.
                let anothers: HashSet<Process> = known
                    .of(id)
                    .filter(|(other, _)| *other != server)
                    .flat_map(|(_, other)| other.shows.keys().cloned())
                    .collect();
                let entry = known
                    .servers
                    .entry((id.clone(), server.clone()))
                    .or_default();
                let titles: HashMap<Process, Title> = scan
                    .agents
                    .iter()
                    .filter(|(agent, _)| !anothers.contains(agent))
                    .map(|(agent, pane)| {
                        let title = match pane {
                            Some(pane) => title(id, pane),
                            None => entry.asked_of.get(agent).cloned().flatten(),
                        };
                        (agent.clone(), title)
                    })
                    .collect();
                if titles.is_empty() {
                    continue;
                }
                entry
                    .shows
                    .retain(|client, _| titles.contains_key(client) || client.alive());
                let written: HashSet<String> = entry
                    .shows
                    .values()
                    .filter_map(|(_, shown)| shown.as_ref())
                    .filter(|shown| shown.transcript.is_some())
                    .map(|shown| shown.session_id.clone())
                    .collect();
                let seen = Seen {
                    recorded_ms: records
                        .get(&server.pid)
                        .into_iter()
                        .flatten()
                        .filter(|record| record.shared && !written.contains(&record.session_id))
                        .map(|record| record.updated_ms)
                        .max()
                        .unwrap_or(0),
                    changed: entry.watch.as_ref().and_then(|(path, _)| changed(path)),
                    titles,
                };
                if entry.failures > 0 {
                    entry.unsay(&seen.titles);
                }
                if !entry.due(&seen, now) {
                    continue;
                }
                harness_plugins::wake(id);
                entry.retries = if entry.changed(&seen) {
                    0
                } else {
                    entry.retries + 1
                };
                if let Some((_, was)) = &mut entry.watch {
                    *was = seen.changed;
                }
                entry.asked = Some(now);
                entry.asked_ms = chrono::Utc::now().timestamp_millis();
                let (id, server) = (id.clone(), server.clone());
                let panes: HashMap<Process, Pane> = scan
                    .agents
                    .iter()
                    .filter_map(|(agent, pane)| Some((agent.clone(), pane.clone()?)))
                    .collect();
                entry.asking = harness_link::aside("harness-clients", move || {
                    answer(id, server, seen.titles, panes)
                });
                if !entry.asking {
                    entry.asked = None;
                }
            }
        }
    });
}

fn changed(folder: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(folder).ok()?.modified().ok()
}

fn answer(
    id: String,
    server: Process,
    titles: HashMap<Process, Title>,
    mut panes: HashMap<Process, Pane>,
) {
    let clients: Vec<_> = titles
        .iter()
        .map(|(process, title)| (process.clone(), title.clone(), panes.remove(process)))
        .collect();
    let looks = known(|known| known.looks.clone());
    let answer = asked(&id, &server, &clients, &|pane| looks.as_ref()?.screen(pane));
    known(|known| {
        let Some(entry) = known.servers.get_mut(&(id, server)) else {
            return;
        };
        entry.answered(titles, answer);
        known.clients.extend(entry.shows.keys().cloned());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use vendetta_harness::wire::Client;

    const FOLDER: &str = "/home/locks";

    fn process(pid: u32) -> Process {
        Process {
            pid,
            start: format!("start-{pid}"),
        }
    }

    fn shown(session_id: &str, transcript: bool) -> Shown {
        Shown {
            session_id: session_id.into(),
            transcript: transcript.then(|| format!("/t/rollout-{session_id}.jsonl").into()),
        }
    }

    fn titles(of: &[(u32, &str)]) -> HashMap<Process, Title> {
        of.iter()
            .map(|(pid, title)| (process(*pid), Some((*title).to_owned())))
            .collect()
    }

    fn seen(of: &[(u32, &str)]) -> Seen {
        Seen {
            titles: titles(of),
            recorded_ms: 0,
            changed: None,
        }
    }

    const SEEN: [(u32, &str); 3] = [(2, "a"), (3, "b"), (4, "own")];

    fn answers(of: &[(u32, Option<Shown>)], silent: bool) -> Result<Clients> {
        Ok(Clients {
            clients: of
                .iter()
                .map(|(pid, shows)| Client {
                    process: process(*pid),
                    shows: shows.clone(),
                    look: false,
                })
                .collect(),
            silent,
            watch: (!silent).then(|| FOLDER.into()),
        })
    }

    /// Server 1, asked at `now`: clients 2 and 3, and 4, which is none.
    fn server(now: Instant, second: Option<Shown>) -> Server {
        let mut server = Server {
            asked: Some(now),
            asked_ms: 1000,
            ..Server::default()
        };
        let shows = [(2, Some(shown("a", true))), (3, second)];
        server.answered(titles(&SEEN), answers(&shows, false));
        server
    }

    fn known(server: Server) -> Known {
        Known {
            clients: server.shows.keys().cloned().collect(),
            servers: [(("h".to_owned(), process(1)), server)].into(),
            looks: None,
        }
    }

    #[test]
    fn a_client_shows_its_own_conversation_and_never_a_guess() {
        let known = known(server(Instant::now(), None));
        let tie = |pid| known.tie("h", &process(pid), |_| true);
        assert_eq!(tie(2), Tie::Shows(process(1), shown("a", true)));
        assert_eq!(tie(3), Tie::Unsure);
        assert_eq!(tie(4), Tie::Own);
        assert_eq!(tie(5), Tie::Unasked, "started since");
    }

    /// A pid used again and a server that ended leave no conversation behind,
    /// and what was a client never counts as running its own.
    #[test]
    fn a_tie_ends_with_its_client_and_its_server() {
        let mut known = known(server(Instant::now(), None));
        let reused = Process {
            pid: 2,
            start: "later".into(),
        };
        assert_eq!(known.tie("h", &reused, |_| true), Tie::Unasked);
        assert_eq!(known.tie("h", &process(2), |_| false), Tie::Unsure);
        known.servers.clear();
        assert_eq!(known.tie("h", &process(2), |_| true), Tie::Unsure);
        assert_eq!(known.tie("h", &process(4), |_| true), Tie::Unasked);
        known
            .servers
            .insert(("h".to_owned(), process(9)), Server::default());
        assert_eq!(known.tie("h", &process(2), |_| true), Tie::Unsure);
    }

    /// While the server does not answer, a client shows what it did only as
    /// long as its terminal says the same.
    #[test]
    fn a_server_that_stops_answering_never_brings_back_a_conversation() {
        for failed in [
            answers(&[(2, None), (3, None)], true),
            Err(anyhow::anyhow!("no answer")),
        ] {
            let mut server = server(Instant::now(), Some(shown("b", true)));
            let retitled = titles(&[(2, "a"), (3, "new"), (4, "own")]);
            server.answered(retitled, failed);
            let mut known = known(server);
            let shows = |known: &Known, pid| known.tie("h", &process(pid), |_| true);
            assert_eq!(shows(&known, 2), Tie::Shows(process(1), shown("a", true)));
            assert_eq!(shows(&known, 3), Tie::Unsure);
            let server = known.servers.values_mut().next().unwrap();
            server.unsay(&titles(&[(2, "new")]));
            server.unsay(&titles(&SEEN));
            assert_eq!(shows(&known, 2), Tie::Unsure, "it had left it");
        }
    }

    #[test]
    fn a_server_is_asked_when_something_changed_and_not_otherwise() {
        let now = Instant::now();
        let mut server = server(now, Some(shown("b", true)));
        let long = now + Duration::from_secs(3600);
        assert!(!server.due(&seen(&SEEN), long), "nothing changed");
        assert!(server.due(&seen(&[(2, "a"), (3, "c"), (4, "own")]), now + AGAIN));
        assert!(!server.due(&seen(&[(3, "c")]), now), "just asked");
        assert!(
            server.due(&seen(&[(2, "a"), (5, "")]), now + AGAIN),
            "one more"
        );
        assert!(!server.due(&seen(&[(2, "a")]), long), "one less");
        let mut loaded = seen(&SEEN);
        loaded.changed = Some(SystemTime::UNIX_EPOCH);
        assert!(server.due(&loaded, now + AGAIN), "a conversation loaded");
        let mut recorded = seen(&SEEN);
        recorded.recorded_ms = 1001;
        assert!(!server.due(&recorded, long), "each shows a certain one");
        server.shows.get_mut(&process(3)).unwrap().1 = Some(shown("b", false));
        assert!(server.due(&recorded, now + RECORDED), "its first prompt");
        assert!(!server.due(&seen(&SEEN), long), "waiting for one");
        server.asking = true;
        assert!(!server.due(&loaded, long));
    }

    #[test]
    fn a_client_left_unknown_is_asked_about_a_few_times_more() {
        let now = Instant::now();
        let mut server = server(now, None);
        for wait in [1, 2, 4] {
            let wait = Duration::from_secs(wait);
            assert!(!server.due(&seen(&SEEN), now + wait - AGAIN / 2));
            assert!(server.due(&seen(&SEEN), now + wait));
            server.retries += 1;
        }
        assert!(!server.due(&seen(&SEEN), now + Duration::from_secs(3600)));
    }

    #[test]
    fn a_server_that_does_not_answer_is_asked_less_and_less() {
        let now = Instant::now();
        let mut server = server(now, None);
        for wait in [2, 4, 8, 16, 32, 60, 60] {
            server.answered(titles(&SEEN), answers(&[(2, None)], true));
            let retitled = seen(&[(2, "new")]);
            assert!(!server.due(&retitled, now + Duration::from_secs(wait) - AGAIN));
            assert!(server.due(&retitled, now + Duration::from_secs(wait)));
        }
        server.answered(titles(&SEEN), answers(&[(2, None)], false));
        assert!(server.due(&seen(&[(2, "new")]), now + AGAIN));
    }
}
