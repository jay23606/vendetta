//! A linked worker's session once welcome: its link parked between passes
//! ([`vendetta_base::park`]), woken by its socket, a line queued for it, or
//! its next tick, and run a pass at a time on the link pool
//! ([`vendetta_base::link::Driver`]); its channels answered on the call pool
//! ([`vendetta_base::link::Calls`]).

use super::{
    Line, Own,
    serve::{Coordinator, FOLDERS, SuspendedPipeEntry, TICK, prepare, send, stopping},
};
use anyhow::{Context, Result, bail};
use std::{
    net::TcpStream,
    os::{fd::AsFd, unix::net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};
use tungstenite::WebSocket;
use vendetta_base::{
    link::{Driver, Handler, Lines, Link, Pass},
    park::{self, Connection},
    poller::{Event as Interest, PollMode, Poller},
};
use vendetta_protocol::Event;

/// Passes one turn on the pool runs at most while messages keep coming;
/// past them the link is due at once, behind the jobs already waiting.
const PASSES: usize = 64;

/// The next tick: every link's on one clock, so a round of ticks wakes
/// one pool thread for them all ([`park::Park`] serves those due together).
fn next_tick() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    let ticks = epoch.elapsed().as_nanos() / TICK.as_nanos() + 1;
    epoch + TICK * u32::try_from(ticks).unwrap_or(u32::MAX)
}

/// The inner poller's keys.
const SOCKET: usize = 0;
const WAKE: usize = 1;

/// A linked worker's session, parked between passes.
pub(super) struct Session {
    socket: WebSocket<TcpStream>,
    /// The socket and the link's wake, as one descriptor the park watches.
    inner: Poller,
    driver: Driver,
    link: Arc<Link>,
    lines: Lines,
    at: At,
    told: Told,
    /// The last pass read a message: more may be buffered past the socket.
    busy: bool,
    /// The socket is watched for room to write: its peer has not read
    /// what is queued.
    writing: bool,
    /// When it ticks next while nothing comes.
    next: Instant,
    result: Result<()>,
    /// Worker connections open now, linked or arriving.
    open: Arc<AtomicUsize>,
}

/// Whose session it is.
struct At {
    coordinator: Arc<Coordinator>,
    id: String,
    name: String,
    session: u64,
}

/// What this worker was last told on its link.
struct Told {
    leases: u64,
    /// The shared stores' versions: none yet.
    shared: [Option<u64>; 4],
    settings: Option<u64>,
    installs: Option<u64>,
    schedules: u64,
    credentials: u64,
    /// Its own link changed the list: it asks once linked, not again for that.
    workers: u64,
    master: Option<vendetta_protocol::rpc::coordinator::MasterWorker>,
    folders: super::proxies::Told,
    folders_at: Instant,
}

impl Session {
    /// Welcomes worker `id`, linked as `session`, and starts its link; none
    /// when that failed, the link ended.
    pub(super) fn start(
        mut socket: WebSocket<TcpStream>,
        coordinator: &Arc<Coordinator>,
        id: &str,
        name: &str,
        session: u64,
        peer_protocol: u32,
        open: Arc<AtomicUsize>,
    ) -> Option<Self> {
        let master_told = coordinator.master.resolve(&coordinator.registry);
        let welcome = Line::Other(Own::Welcome {
            worker_id: id.to_owned(),
            build: coordinator.registry.build().clone(),
            master: master_told.clone(),
            proxies: coordinator.proxies.clone(),
            protocol: (peer_protocol >= 7).then_some(peer_protocol),
        });
        if let Err(error) = send(&mut socket, &welcome) {
            super::serve::ended(&mut socket, coordinator, id, session);
            eprintln!("Coordinator: a worker's link: {error:#}");
            open.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        let accept = {
            let calls = coordinator.calls.clone();
            let handle: Arc<Handler> = {
                let (coordinator, id) = (Arc::downgrade(coordinator), id.to_owned());
                Arc::new(move |method: &str, params| {
                    let coordinator = coordinator
                        .upgrade()
                        .context("The coordinator is stopping")?;
                    super::serve::worker_call(&coordinator, &id, method, params)
                })
            };
            Box::new(move || -> Result<UnixStream> {
                let (near, far) = UnixStream::pair()?;
                calls.serve(far, handle.clone())?;
                Ok(near)
            })
        };
        let on_event = {
            let (coordinator, id) = (Arc::downgrade(coordinator), id.to_owned());
            Box::new(move |event| {
                if let Some(coordinator) = coordinator.upgrade() {
                    // Its proxy targets may have changed: the proxies ask again.
                    if matches!(event, Event::ProxyTargets | Event::Sandboxes) {
                        coordinator.proxy_targets.changed();
                    }
                    coordinator.router.event(&id, event);
                }
            })
        };
        let (link, lines) =
            vendetta_base::link::Link::new(vendetta_link::Side::Listener, accept, on_event);
        link.set_resumable_pipes(peer_protocol >= 7);
        {
            let mut active = coordinator.active_sessions.lock().unwrap();
            active.0 += 1;
            *active.1.entry(id.to_owned()).or_insert(0) += 1;
        }
        let told = Told {
            leases: 0,
            shared: [None; 4],
            settings: None,
            installs: None,
            schedules: 0,
            credentials: 0,
            workers: coordinator.registry.version(),
            master: master_told,
            folders: super::proxies::Told::default(),
            folders_at: Instant::now() - FOLDERS,
        };
        coordinator.router.add(id, name, link.clone());
        super::proxies::linked(coordinator, id);
        if peer_protocol >= 7 {
            let now = Instant::now();
            let mut map = coordinator.suspended_pipes.lock().unwrap();
            map.retain(|_, entry| entry.expires > now);
            let opener_keys: Vec<_> = map
                .iter()
                .filter(|((worker_id, _), entry)| {
                    worker_id == id
                        && entry.pipe.target == super::tools::TARGET
                        && entry.pipe.socket_name == super::tools::SOCKET
                })
                .map(|(k, _)| k.clone())
                .collect();
            let opener_pipes: Vec<_> = opener_keys
                .into_iter()
                .filter_map(|key| map.remove(&key).map(|entry| entry.pipe))
                .collect();
            if !opener_pipes.is_empty() {
                link.resume_pipes(opener_pipes);
            }
        }
        // Every other worker rereads: this one's agents joined the fleet.
        for event in [Event::Agents, Event::History, Event::Sandboxes] {
            coordinator.router.event(id, event);
        }
        let at = At {
            coordinator: coordinator.clone(),
            id: id.to_owned(),
            name: name.to_owned(),
            session,
        };
        let inner = match Poller::new() {
            Ok(inner) => inner,
            // The link's own reader of channels could not start either.
            Err(error) => panic!("A link's poller: {error}"),
        };
        let mut session = Self {
            inner,
            socket,
            driver: Driver::new(),
            link,
            lines,
            at,
            told,
            // A first pass reads at once: the worker may have spoken already.
            busy: true,
            writing: false,
            next: Instant::now(),
            result: Ok(()),
            open,
        };
        // From here its end ([`Connection::end`]) undoes what it started.
        // Never blocking: a pass reads until the socket has no more and
        // waits on nothing, as a write the worker does not read yet waits in
        // the socket's buffer for room ([`Pass::Wait`]'s `write`).
        let watched = prepare(session.socket.get_ref())
            .and_then(|()| Ok(session.socket.get_ref().set_nonblocking(true)?))
            .and_then(|()| {
                session.inner.add(
                    session.socket.get_ref(),
                    Interest::readable(SOCKET),
                    PollMode::Level,
                )?;
                session.inner.add(
                    &session.link.wake_fd(),
                    Interest::readable(WAKE),
                    PollMode::Level,
                )?;
                Ok(())
            });
        if let Err(error) = watched {
            session.result = Err(error);
            session.end();
            return None;
        }
        Some(session)
    }
}

impl Session {
    /// Watches the socket for room to write while `write`; false when it
    /// could not.
    fn watch_write(&mut self, write: bool) -> bool {
        if write == self.writing {
            return true;
        }
        let interest = if write {
            Interest::all(SOCKET)
        } else {
            Interest::readable(SOCKET)
        };
        if let Err(error) = self
            .inner
            .modify(self.socket.get_ref(), interest, PollMode::Level)
        {
            self.result = Err(error.into());
            return false;
        }
        self.writing = write;
        true
    }
}

impl Connection for Session {
    fn fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.inner.as_fd()
    }

    fn serve(&mut self) -> bool {
        let Self {
            socket,
            driver,
            link,
            lines,
            at,
            told,
            ..
        } = self;
        for _ in 0..PASSES {
            let readable = self.busy || park::readable_now(socket.get_ref().as_fd());
            let pass = driver.pass(
                socket,
                link,
                lines,
                readable,
                &mut |own| at.own(link, own),
                &mut || told.tick(at, link),
            );
            match pass {
                Ok(Pass::Busy) => self.busy = true,
                // What the pass queued (a pong, what its tick told) goes
                // out at once, as the loop on a thread of its own sends it.
                Ok(Pass::Wait { write: false }) if link.has_queued() => self.busy = false,
                Ok(Pass::Wait { write }) => {
                    self.busy = false;
                    self.next = next_tick();
                    return self.watch_write(write);
                }
                Ok(Pass::Ended) => return false,
                Err(error) => {
                    self.result = Err(error);
                    return false;
                }
            }
        }
        true
    }

    fn idle(&mut self) {}

    const QUICK: bool = true;

    /// Lines queued for the worker, while it sent nothing and no tick is
    /// due, go out on the poller: a fan-out's requests cost no hand-off.
    /// Its socket never blocks.
    fn quick(&mut self) -> Option<bool> {
        if self.busy
            || Instant::now() >= self.next
            || park::readable_now(self.socket.get_ref().as_fd())
        {
            return None;
        }
        match self.driver.send(&mut self.socket, &self.link, &self.lines) {
            Ok(Some(write)) => Some(self.watch_write(write)),
            Ok(None) => None,
            Err(error) => {
                self.result = Err(error);
                Some(false)
            }
        }
    }

    fn due(&self) -> Option<Instant> {
        Some(if self.busy { Instant::now() } else { self.next })
    }

    fn end(self) {
        let Self {
            mut socket,
            inner,
            link,
            at,
            result,
            open,
            ..
        } = self;
        inner.delete(socket.get_ref());
        // Its last words wait, briefly, as the link's writes did ([`prepare`]).
        let _ = socket.get_ref().set_nonblocking(false);
        inner.delete(&link.wake_fd());
        let suspended = link.suspend();
        let At {
            coordinator,
            id,
            session,
            ..
        } = at;
        if !suspended.is_empty() && coordinator.registry.holds(&id, session) {
            let expires = Instant::now() + super::serve::suspend_ttl();
            let mut map = coordinator.suspended_pipes.lock().unwrap();
            map.retain(|_, entry| entry.expires > Instant::now());
            for pipe in suspended {
                let key = (id.clone(), pipe.id.clone());
                map.insert(key, SuspendedPipeEntry { pipe, expires });
            }
        }
        coordinator.pipe_ready.notify_all();
        coordinator.router.remove(&id, &link);
        coordinator.proxy_targets.changed();
        // And again: its agents left the fleet.
        for event in [Event::Agents, Event::History, Event::Sandboxes] {
            coordinator.router.event(&id, event);
        }
        {
            let mut active = coordinator.active_sessions.lock().unwrap();
            active.0 = active.0.saturating_sub(1);
            if let Some(count) = active.1.get_mut(&id) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    active.1.remove(&id);
                }
            }
        }
        coordinator.pipe_ready.notify_all();
        super::serve::ended(&mut socket, &coordinator, &id, session);
        if let Err(error) = result {
            eprintln!("Coordinator: a worker's link: {error:#}");
        }
        open.fetch_sub(1, Ordering::AcqRel);
    }
}

impl At {
    /// A line of the link's own from the worker.
    fn own(&self, link: &Arc<Link>, own: Own) -> Result<()> {
        let (coordinator, id, name) = (&self.coordinator, self.id.as_str(), &self.name);
        match own {
            Own::Paired { devices, web_push } => {
                if let Err(error) =
                    super::plugins::adopt(coordinator, id, &devices, web_push.as_ref())
                {
                    eprintln!("Coordinator: {name}'s devices: {error:#}");
                }
            }
            Own::PluginsState(plugins) => coordinator.installs.report(id, name, &plugins),
            Own::Reads { reads } => {
                if let Err(error) = super::plugins::take_reads(&reads) {
                    eprintln!("Coordinator: {name}'s read markers: {error:#}");
                }
            }
            // A connection to one of its own proxy targets, never another's.
            Own::Connect {
                s,
                target,
                socket,
                id: pipe_id,
            } => match target.strip_prefix("tools:") {
                // Another gateway's, this worker's tools plugin asking.
                Some(provider) => super::tools::pipe(coordinator, id, link, s, provider, &socket),
                None => link.join_pipe_resumable(
                    s,
                    pipe_id,
                    &target,
                    &socket,
                    super::proxies::socket(coordinator, id, &target, &socket),
                ),
            },
            Own::ResumePipe {
                s,
                id: pipe_id,
                rx_written,
                wrote_eof,
            } => match super::serve::take_suspended_pipe(coordinator, id, &pipe_id) {
                Some(entry) => link.resume_accepted(s, entry.pipe, rx_written, wrote_eof),
                None => link.refuse_pipe(s, "Pipe timed out or ended before relink"),
            },
            Own::ResumedPipe {
                s,
                rx_written,
                wrote_eof,
            } => link.finish_resume_open(s, rx_written, wrote_eof),
            other => bail!("Unexpected line from a linked worker: {other:?}"),
        }
        Ok(())
    }
}

impl Told {
    /// What this worker is told on its link: the grants when they change,
    /// its part in a rollout, and the Master's worker. False once the link
    /// is to end.
    fn tick(&mut self, at: &At, link: &Link) -> Result<bool> {
        let (coordinator, id, name) = (&at.coordinator, at.id.as_str(), &at.name);
        // The workers changed, as one linked or its icon: it asks again.
        let workers = coordinator.registry.version();
        if workers != self.workers {
            self.workers = workers;
            link.event(&Event::Workers);
        }
        let leases = coordinator.leases.version();
        if leases != self.leases {
            self.leases = leases;
            link.send(&Line::Other(Own::Leases {
                grants: coordinator.leases.all(),
            }))?;
        }
        // Every schedule, whenever they change: the worker's cache.
        if coordinator.schedules.version() != self.schedules {
            let (version, records) = coordinator.schedules.records();
            self.schedules = version;
            link.send(&Line::Other(Own::Schedules { version, records }))?;
        }
        for own in coordinator.rollouts.take(id) {
            link.send(&Line::Other(own))?;
        }
        let credentials = coordinator.credentials.version();
        if credentials != self.credentials {
            self.credentials = credentials;
            link.send(&Line::Other(Own::Credentials {
                versions: coordinator.credentials.versions(),
            }))?;
        }
        // The Master's worker moved: this worker hears it at once.
        let now = coordinator.master.resolve(&coordinator.registry);
        if now != self.master {
            link.send(&Line::Other(Own::Master(now.clone())))?;
            self.master = now;
        }
        // Its proxy targets' folders, for it to mirror, when they change.
        if self.folders_at.elapsed() >= FOLDERS {
            self.folders_at = Instant::now();
            if let Some(own) = self.folders.next(coordinator, id) {
                link.send(&Line::Other(own))?;
            }
        }
        // Teams, mutes, order, and pins, whole, at first and whenever one changes.
        for (index, version) in coordinator.shared.versions().into_iter().enumerate() {
            if self.shared[index] != Some(version) {
                let (store, version, value) = coordinator.shared.whole(index);
                link.send(&Line::Other(Own::Shared {
                    store: store.to_owned(),
                    version,
                    value,
                }))?;
                self.shared[index] = Some(version);
            }
        }
        // Shared settings and placement rules, at first and on each change.
        if self.settings != Some(coordinator.settings.version()) {
            let held = coordinator.settings.held();
            self.settings = Some(held.version);
            link.send(&Line::Other(Own::SharedSettings {
                version: held.version,
                name: name.to_owned(),
                entries: held.entries,
                placement: held.placement,
            }))?;
        }
        // Plugins installed where enabled, at first and on each change.
        if self.installs != Some(coordinator.installs.version()) {
            let installs = coordinator.installs.whole();
            self.installs = Some(installs.version);
            link.send(&Line::Other(Own::Installs(installs)))?;
        }
        Ok(stopping().is_none() && coordinator.registry.holds(id, at.session))
    }
}
