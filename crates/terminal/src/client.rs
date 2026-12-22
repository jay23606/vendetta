//! Every terminal of this user, as a process reaches them over their sockets
//! (docs/terminals.md): found and rechecked once a second, each behind
//! [`Backend`], routed by the kind in a server identity, and showing a pane
//! through whichever viewport can. The worker builds its launch rules on
//! top; the TUI uses it as it is.
use crate::{
    Backend, Input as Typed, LaunchDestination, Pane, Pin, Scope, Screen, Session, TerminalRef,
    Viewport,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// A process and its ancestors, as far as `descendant` would look.
fn ancestry(mut pid: u32) -> std::collections::HashSet<u32> {
    let mut chain = std::collections::HashSet::new();
    for _ in 0..64 {
        chain.insert(pid);
        let Some(parent) = vendetta_protocol_rt::process::info(pid)
            .map(|(parent, _)| parent)
            .filter(|parent| *parent > 0 && *parent != pid)
        else {
            break;
        };
        pid = parent;
    }
    chain
}

/// Whether a terminal process serves a connection from another host.
fn remote_terminal(pid: u32) -> bool {
    vendetta_protocol_rt::process::environment(pid).is_some_and(|environment| {
        environment
            .split(|byte| *byte == 0)
            .any(|entry| entry.starts_with(b"SSH_CONNECTION=") || entry.starts_with(b"SSH_TTY="))
    })
}

/// Pin `pane` to the process it runs now.
pub fn pinned<A>(pane: &Pane<A>) -> Result<Pin> {
    let start = vendetta_protocol_rt::process::process_start(pane.pid);
    ensure!(
        !pane.dead && !start.is_empty(),
        "The preview pane has closed."
    );
    Ok(Pin {
        location: pane.location(),
        pid: pane.pid,
        start,
    })
}

/// The tmux socket Vendetta names: the one given, else the server this process
/// runs in, else tmux's default, which need not be running.
pub fn resolve_socket(socket: Option<PathBuf>) -> Result<PathBuf> {
    let socket = socket
        .or_else(|| {
            let tmux = vendetta_instance::var("TMUX").ok()?;
            let socket = tmux.rsplitn(3, ',').nth(2)?;
            (!socket.is_empty()).then(|| PathBuf::from(socket))
        })
        .unwrap_or_else(vendetta_protocol_rt::default_tmux_socket);
    crate::canonical_socket(&socket)
}

/// Whether a tmux terminal serves the server at `socket`. A process names one tmux
/// server and never acts on another; a terminal that cannot say serves none.
fn serves(remote: &crate::rpc::Remote, socket: &Path, deadline: Instant) -> bool {
    let Ok(key) = remote.server_key_by(deadline) else {
        return false;
    };
    let address = crate::server_parts(&key).map_or(key.as_str(), |(address, ..)| address);
    let canonical = |path: &Path| crate::canonical_socket(path).ok();
    canonical(Path::new(address)).is_some_and(|served| Some(served) == canonical(socket))
}

/// `find`'s answer, tried again every [`STARTING_POLL`] for up to `window`
/// while it fails and what it looks for is `expected`.
fn while_starting<T>(
    expected: bool,
    window: Duration,
    mut find: impl FnMut() -> Result<T>,
) -> Result<T> {
    let deadline = Instant::now() + window;
    loop {
        let found = find();
        if found.is_ok() || !expected || Instant::now() >= deadline {
            return found;
        }
        std::thread::sleep(STARTING_POLL);
    }
}

/// Every terminal of this user. `socket` scopes the Master, Personal Hub, and the
/// launches the scheduler makes. Terminals are plugins the worker runs, found by
/// their sockets, rechecked at most once a second.
#[derive(Clone)]
pub struct Terminals {
    socket: PathBuf,
    inventory: Arc<Mutex<Inventory>>,
    discovery: Arc<Discovery>,
    /// Where a launch with no place to follow goes, if not `[launch] terminal`.
    preferred: Option<String>,
    settings: Arc<Settings>,
}

/// One terminal's panes and viewports as it lists them, for who sees what.
pub struct Listing {
    pub kind: String,
    /// Whether it answered; one that did not has the panes it listed last.
    pub answers: bool,
    /// Whether its panes outlive the terminal the owner closes (tmux). Its
    /// viewports are then clients, each drawing in a terminal of its own, not
    /// windows it draws itself (Kitty).
    pub persistent: bool,
    /// Among them a window showing another terminal's client, which
    /// [`Terminals::panes`] leaves out.
    pub panes: Vec<crate::Pane>,
    pub viewports: Vec<Viewport>,
}

/// What the process holding the terminals decides for them.
pub struct Settings {
    /// The kind a launch with no place to follow goes to: `[launch] terminal`.
    pub default_kind: Box<dyn Fn() -> String + Send + Sync>,
    /// Brings forward the desktop window that holds a process, where a terminal
    /// cannot raise itself.
    pub raise: Box<dyn Fn(u32) + Send + Sync>,
    /// Whether to find the terminals that run; unit tests never reach the owner's.
    pub discover: bool,
    /// Whether a terminal of this kind is configured to run, so a launch waits
    /// for it while it starts.
    pub expected: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// Terminals in this process, such as a unit test's own tmux.
    pub local: Vec<Arc<dyn Backend>>,
}

#[derive(Default)]
struct Inventory {
    checked: Option<Instant>,
    remotes: Vec<Arc<crate::rpc::Remote>>,
    /// Each terminal's last panes, so a terminal restarting reads as unavailable,
    /// not as its agents having moved or ended.
    panes: HashMap<String, (Instant, Vec<crate::Pane>)>,
    /// Each kind's host processes, by PID and start, every one its plugin
    /// has named while it runs: a tmux server, a Kitty.
    hosts: HashMap<String, Vec<(u32, String)>>,
    server_key: Option<(Instant, String)>,
}

/// The inventory of the terminals of tmux server `socket`, shared while
/// any holds it.
fn shared_inventory(socket: &Path) -> (Arc<Mutex<Inventory>>, Arc<Discovery>) {
    type Shared = HashMap<
        PathBuf,
        (
            std::sync::Weak<Mutex<Inventory>>,
            std::sync::Weak<Discovery>,
        ),
    >;
    vendetta_instance::instance_local! {
        static SHARED: Mutex<Shared> = Mutex::new(HashMap::new());
    }
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((inventory, discovery)) = shared.get(socket)
        && let (Some(inventory), Some(discovery)) = (inventory.upgrade(), discovery.upgrade())
    {
        return (inventory, discovery);
    }
    shared.retain(|_, (inventory, _)| inventory.strong_count() > 0);
    let (inventory, discovery) = (Arc::default(), Arc::default());
    shared.insert(
        socket.to_owned(),
        (Arc::downgrade(&inventory), Arc::downgrade(&discovery)),
    );
    (inventory, discovery)
}

/// Adds the hosts `servers` name to `kind`'s, keeping every one named before
/// while that same process runs: a listing that misses a host, as one too
/// busy to answer its plugin, does not make it unreported.
fn note_hosts<'a>(inventory: &mut Inventory, kind: &str, servers: impl Iterator<Item = &'a str>) {
    let hosts = inventory.hosts.entry(kind.to_owned()).or_default();
    let before = hosts.len();
    for (_, pid, start, _) in servers.filter_map(crate::server_parts) {
        if !hosts.iter().any(|(known, at)| *known == pid && at == start) {
            hosts.push((pid, start.to_owned()));
        }
    }
    if hosts.len() > before {
        hosts.retain(|(pid, start)| vendetta_protocol_rt::process::process_start(*pid) == *start);
    }
}

/// One discovery at a time of a shared inventory, held while it runs, with
/// when the last one started.
#[derive(Default)]
struct Discovery(Mutex<Option<Instant>>);

/// How often the terminal sockets are rechecked: a second, or
/// `VENDETTA_TEST_TERMINAL_DISCOVERY_MS` in a test.
fn discovery_every() -> Duration {
    vendetta_protocol::timer("TERMINAL_DISCOVERY", Duration::from_secs(1))
}
/// The most one discovery takes, however many sockets there are and however
/// slowly they answer: those not answered by then are not found this time.
/// Two seconds, or `VENDETTA_TEST_TERMINAL_DISCOVERY_BY_MS` in a test.
fn discovery_by() -> Duration {
    vendetta_protocol::deadline("TERMINAL_DISCOVERY_BY", Duration::from_secs(2))
}
/// How long a launch waits for a configured terminal that is still starting:
/// a worker just started, or its terminal plugin restarting.
const STARTING: Duration = Duration::from_secs(15);
/// How often it looks again meanwhile.
const STARTING_POLL: Duration = Duration::from_millis(200);
/// How long a terminal's panes outlast the terminal before they count as gone.
const PANES_OUTLIVE: Duration = Duration::from_secs(30);

impl Terminals {
    pub fn new(socket: PathBuf, settings: Settings) -> Self {
        // Every connection's terminals of one server share what was found of
        // them: one discovery a second and one kept connection each, not one
        // per caller.
        let (inventory, discovery) = if settings.discover {
            shared_inventory(&socket)
        } else {
            Default::default()
        };
        Self {
            socket,
            inventory,
            discovery,
            preferred: None,
            settings: Arc::new(settings),
        }
    }

    /// The tmux server these terminals are scoped to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// These terminals, sending launches with no place to follow to `kind`.
    pub fn preferring(&self, kind: Option<String>) -> Self {
        Self {
            preferred: kind.or_else(|| self.preferred.clone()),
            ..self.clone()
        }
    }

    /// Every running terminal. A discovery a second finds them: one never
    /// made, or asked for anew, is waited for; a due one under way on another
    /// thread is not, and what was found last stands meanwhile.
    pub fn backends(&self) -> Vec<Arc<dyn Backend>> {
        let checked = self
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .checked;
        match checked {
            None => {
                let last = self
                    .discovery
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                // Another thread's, finished while this one waited, stands.
                if self
                    .inventory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .checked
                    .is_none()
                {
                    self.discover(last);
                }
            }
            Some(at) if at.elapsed() >= discovery_every() => {
                if let Ok(last) = self.discovery.0.try_lock() {
                    self.discover(last);
                }
            }
            Some(_) => {}
        }
        let mut backends: Vec<Arc<dyn Backend>> = self.settings.local.clone();
        backends.extend(
            self.inventory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remotes
                .iter()
                .map(|remote| remote.clone() as Arc<dyn Backend>),
        );
        backends
    }

    /// Finds the running terminals again unless a discovery started at or
    /// after `since` has finished, though a socket did not answer it in time, waiting for one under way: the inventory is
    /// shared, so one found before a terminal started would otherwise miss it,
    /// and its panes, for up to [`discovery_every`]. For what must judge a terminal
    /// as it is now, such as who the owner is. Takes [`discovery_by`] at most,
    /// twice when one under way is waited for.
    pub fn rediscover_since(&self, since: Instant) {
        let last = self
            .discovery
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if last.is_none_or(|started| started < since) {
            self.discover(last);
        }
    }

    /// One discovery, `last` held throughout; the inventory is locked only to
    /// read what was known and to store what was found, never while a
    /// terminal is asked.
    fn discover(&self, mut last: std::sync::MutexGuard<'_, Option<Instant>>) {
        let started = Instant::now();
        let deadline = started + discovery_by();
        // A unit test must never reach the terminals the owner is running.
        let found = if self.settings.discover {
            let known = self
                .inventory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remotes
                .clone();
            crate::rpc::Remote::discover(&known, deadline)
                .into_iter()
                .filter(|(remote, fresh)| {
                    !fresh || remote.kind() != crate::TMUX || serves(remote, &self.socket, deadline)
                })
                .map(|(remote, _)| remote)
                .collect()
        } else {
            Vec::new()
        };
        let mut inventory = self
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        inventory.remotes = found;
        inventory.checked = Some(started);
        inventory.server_key = None;
        *last = Some(started);
    }

    fn default_kind(&self) -> String {
        match &self.preferred {
            Some(kind) => kind.clone(),
            None => (self.settings.default_kind)(),
        }
    }

    /// Where a launch goes without a place to follow: `[launch] terminal`, else tmux.
    pub fn default_terminal(&self) -> Result<Arc<dyn Backend>> {
        let kind = self.default_kind();
        let found = self
            .backends()
            .into_iter()
            .find(|backend| backend.kind() == kind);
        found.with_context(|| format!("The {kind} terminal is not running"))
    }

    /// The default terminal for a launch: one configured but still starting
    /// is waited for, up to [`STARTING`].
    pub fn launch_terminal(&self) -> Result<Arc<dyn Backend>> {
        let expected = (self.settings.expected)(&self.default_kind());
        while_starting(expected, STARTING, || {
            let found = self.default_terminal();
            if found.is_err() {
                // Look for its socket again on the next try.
                let mut inventory = self
                    .inventory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                inventory.checked = None;
                inventory.server_key = None;
            }
            found
        })
    }

    /// The terminal of a server identity; identities of no running terminal are refused.
    pub fn terminal_of(&self, server: &str) -> Result<Arc<dyn Backend>> {
        let kind = crate::server_kind(server).context("This has no terminal to act on")?;
        self.backends()
            .into_iter()
            .find(|backend| backend.kind() == kind)
            .with_context(|| format!("The {kind} terminal is not running"))
    }

    /// The sessions of the terminal of `server`.
    pub fn sessions_of(&self, server: &str) -> Result<Vec<Session>> {
        Ok(self.terminal_of(server)?.sessions()?.1)
    }

    /// Size the pane at `location` for a preview of `width`×`height`, where its
    /// terminal may (see [`crate::Backend::fit`]).
    pub fn fit(
        &self,
        viewport: Option<&str>,
        location: &TerminalRef,
        width: u16,
        height: u16,
    ) -> Result<()> {
        self.terminal_of(&location.server)?
            .fit(viewport, location, width, height)
    }

    /// Put back a tab [`Self::fit`] held for `viewport` (see [`crate::Backend::unfit`]).
    pub fn unfit(&self, location: &TerminalRef, rezoom: bool) -> Result<()> {
        self.terminal_of(&location.server)?.unfit(location, rezoom)
    }

    pub fn screen_at(&self, location: &TerminalRef) -> Result<Screen> {
        // A chooser previewing its own pane would mirror itself.
        let own = vendetta_protocol_rt::process::descriptor(std::process::id(), 0)
            .map(|path| path.to_string_lossy().into_owned());
        self.terminal_of(&location.server)?
            .screen(location, own.as_deref())
    }

    /// Where process `pid` is shown, for its hook's record; a process in no
    /// terminal asks nothing of them. Its caller only asks for a process whose
    /// environment names a terminal: one the shared inventory has not found
    /// yet, as one just started, is looked for again before it reads as none.
    pub fn placement(
        &self,
        pid: u32,
        start: &str,
        terminal: &[String],
    ) -> Option<crate::Placement> {
        let began = Instant::now();
        let ask = || {
            self.backends()
                .iter()
                .find_map(|backend| backend.placement(pid, start, terminal).ok().flatten())
        };
        ask().or_else(|| {
            self.rediscover_since(began);
            ask()
        })
    }

    pub fn type_into(&self, pin: &Pin, what: &Typed) -> Result<()> {
        self.terminal_of(&pin.location.server)?.input(pin, what)
    }

    pub fn rename(&self, scope: Scope, location: &TerminalRef, name: &str) -> Result<()> {
        self.terminal_of(&location.server)?
            .rename(scope, location, name)
    }

    pub fn close(&self, scope: Scope, location: &TerminalRef) -> Result<()> {
        self.terminal_of(&location.server)?.close(scope, location)
    }

    /// Show `location` in `viewport`, or where this process runs. A viewport of
    /// another terminal shows it through whichever of the pane's terminal's viewports
    /// runs inside it, else one reachable beside it, else a new attachment.
    pub fn show(&self, viewport: Option<&str>, location: &TerminalRef) -> Result<()> {
        let viewport = self.current_viewport(viewport)?;
        let backend = self.terminal_of(&location.server)?;
        let Some(viewport) = viewport else {
            backend.open(None, location)?;
            self.raise(&*backend, location);
            if let Some(command) = backend.attach_command(location)? {
                // A plain terminal window becomes a client of the pane's terminal.
                let status = vendetta_instance::command(&command[0])
                    .args(&command[1..])
                    .env_remove("TMUX")
                    .status()?;
                ensure!(status.success(), "Terminal attachment failed");
            }
            return Ok(());
        };
        let front = self.terminal_of(&viewport)?;
        if front.kind() == backend.kind() {
            return backend.open(Some(&viewport), location);
        }
        let outer = front
            .viewports()?
            .into_iter()
            .find(|candidate| candidate.id == viewport)
            .context("Originating terminal disappeared")?;
        let behind = backend.viewports()?;
        // The pane's terminal shows through this very window.
        if let Some(inner) = behind
            .iter()
            .find(|inner| vendetta_protocol_rt::process::descendant(inner.pid, outer.pid))
        {
            return backend.open(Some(&inner.id), location);
        }
        // This window shows through the pane's terminal, as tmux inside Kitty does.
        if behind
            .iter()
            .any(|around| vendetta_protocol_rt::process::descendant(outer.pid, around.pid))
        {
            backend.open(None, location)?;
            self.raise(&*backend, location);
            return Ok(());
        }
        // A terminal over SSH cannot bring a window of the desktop forward.
        if remote_terminal(outer.pid) && !backend.persistent() {
            anyhow::bail!(
                "This agent runs in {} on the desktop; preview it and type into it from here",
                backend.kind()
            );
        }
        if backend.attach_command(location)?.is_none() {
            backend.open(None, location)?;
            self.raise(&*backend, location);
            return Ok(());
        }
        // A viewport of the pane's terminal beside this one, in the same terminal.
        let windows = front.viewports()?;
        for inner in &behind {
            if let Some(window) = windows
                .iter()
                .find(|window| vendetta_protocol_rt::process::descendant(inner.pid, window.pid))
            {
                backend.open(Some(&inner.id), location)?;
                let server = front
                    .panes()?
                    .into_iter()
                    .find(|pane| pane.id == window.pane)
                    .context("Originating terminal disappeared")?
                    .location();
                return front.open(Some(&window.id), &server);
            }
        }
        if let Some(inner) = behind.first() {
            // Shown by a window this terminal cannot reach, such as another desktop's.
            return backend.open(Some(&inner.id), location);
        }
        let command = backend
            .attach_command(location)?
            .context("This terminal cannot be shown elsewhere")?;
        let parts: Vec<&str> = command.iter().map(String::as_str).collect();
        let home = vendetta_instance::var("HOME").unwrap_or_else(|_| "/".into());
        let receipt = front.place(
            &home,
            LaunchDestination::New {
                name: &outer.session_name,
            },
            &parts,
        )?;
        front.open(Some(&viewport), &receipt.location())
    }

    /// What a viewport shows, through any terminal running inside it.
    pub fn innermost(&self, viewport: &str) -> Option<Viewport> {
        let viewports = self.viewports();
        let outer = viewports
            .iter()
            .find(|candidate| candidate.id == viewport)?;
        let inner = viewports.iter().find(|candidate| {
            crate::server_kind(&candidate.id) != crate::server_kind(&outer.id)
                && vendetta_protocol_rt::process::descendant(candidate.pid, outer.pid)
        });
        Some(inner.unwrap_or(outer).clone())
    }

    /// The kind of terminal a viewport's innermost pane belongs to.
    pub fn innermost_kind(&self, viewport: &str) -> Option<String> {
        let shown = self.innermost(viewport)?;
        crate::server_kind(&shown.id).map(str::to_owned)
    }

    /// A pane of the Agents of the project a viewport shows, for the key that
    /// opens them.
    pub fn agents_pane(&self, viewport: &str) -> Result<TerminalRef> {
        let shown = self
            .innermost(viewport)
            .context("Originating terminal disappeared")?;
        let panes = self.panes::<()>()?;
        let project = panes
            .iter()
            .find(|pane| pane.id == shown.pane)
            .map(|pane| pane.session_name.clone())
            .context("This terminal shows no project")?;
        panes
            .iter()
            .filter(|pane| pane.session_name == project && pane.managed_project.is_some())
            .max_by_key(|pane| (pane.window_active && pane.active, pane.activity))
            .map(Pane::location)
            .with_context(|| format!("{project} has no Agents yet"))
    }

    pub fn popup(&self, viewport: &str, title: &str, command: &[&str]) -> Result<()> {
        self.terminal_of(viewport)?.popup(viewport, title, command)
    }

    /// The viewports of every terminal, each terminal's most recently used first.
    pub fn viewports(&self) -> Vec<Viewport> {
        self.backends()
            .iter()
            .filter_map(|backend| backend.viewports().ok())
            .flatten()
            .collect()
    }

    /// A desktop-wide key in desktop window `window`, taken by the terminal whose
    /// window it is; false when none's.
    pub fn shortcut(
        &self,
        window: u32,
        key: &str,
        action: &str,
        program: &[String],
    ) -> Result<bool> {
        for backend in self.backends() {
            if backend.shortcut(window, key, action, program)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The outermost viewport inside desktop window `window`: its terminal's,
    /// before a multiplexer's client running in that terminal.
    pub fn viewport_in(&self, window: u32) -> Option<String> {
        // Steps from a viewport's process up to the window's.
        let depth = |mut pid: u32| {
            let mut steps = 0;
            while pid != window && pid > 1 && steps < 64 {
                pid = vendetta_protocol_rt::process::info(pid).map_or(0, |(parent, _)| parent);
                steps += 1;
            }
            steps
        };
        self.viewports()
            .into_iter()
            .filter(|viewport| vendetta_protocol_rt::process::descendant(viewport.pid, window))
            .min_by_key(|viewport| depth(viewport.pid))
            .map(|viewport| viewport.id)
    }

    /// Float `command` over the focused desktop window, through a terminal that can.
    pub fn float(&self, command: &[String]) -> Result<()> {
        for backend in self.backends() {
            if backend.float(command)? {
                return Ok(());
            }
        }
        anyhow::bail!("Nothing here can float the chooser over the desktop; Kitty can")
    }

    /// The viewport this process runs in, given an explicit one or found from
    /// its environment.
    pub fn current_viewport(&self, viewport: Option<&str>) -> Result<Option<String>> {
        if let Some(viewport) = viewport {
            return Ok(Some(viewport.to_owned()));
        }
        for backend in self.backends() {
            if let Some(found) = backend.current_viewport(None, std::process::id())? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Pane IDs the owner focused, newest first within each terminal, with the
    /// `first` kind's ahead of the others.
    pub fn recent_panes(&self, first: Option<&str>) -> Vec<String> {
        let mut backends = self.backends();
        backends.sort_by_key(|backend| Some(backend.kind().as_str()) != first);
        backends
            .iter()
            .filter_map(|backend| backend.recent_panes().ok())
            .flatten()
            .collect()
    }

    /// The terminal's own chooser in `viewport`.
    pub fn native_chooser(&self, viewport: Option<&str>) -> Result<()> {
        match viewport {
            Some(viewport) => self.terminal_of(viewport)?.native_chooser(Some(viewport)),
            None => self.default_terminal()?.native_chooser(None),
        }
    }

    /// The pane this process runs in, whichever terminal holds it.
    pub fn current_pane(&self) -> Option<(String, String)> {
        self.backends().iter().find_map(|backend| {
            let pane = backend.current_pane(std::process::id()).ok()??;
            Some((backend.kind(), pane))
        })
    }

    /// Whether a viewport's terminal lets graphics through to the window it runs in.
    pub fn graphics_pass(&self, viewport: Option<&str>) -> Result<bool> {
        match viewport {
            Some(viewport) => self.terminal_of(viewport)?.graphics_pass(),
            None => self.default_terminal()?.graphics_pass(),
        }
    }

    /// The session named `project` in the terminal of `server`, or the default
    /// terminal when it has none yet.
    pub fn find_project(
        &self,
        project: &str,
        server: &str,
    ) -> Result<(Arc<dyn Backend>, Option<String>)> {
        let backend = if server.is_empty() {
            self.launch_terminal()?
        } else {
            self.terminal_of(server)?
        };
        let (_, sessions) = backend.sessions()?;
        let id = sessions
            .into_iter()
            .find(|session| session.name == project)
            .map(|session| session.id);
        Ok((backend, id))
    }

    /// Whether a session named `name` already exists in the default terminal.
    pub fn session_named(&self, name: &str) -> bool {
        self.default_terminal()
            .and_then(|backend| backend.sessions())
            .is_ok_and(|(_, sessions)| sessions.iter().any(|session| session.name == name))
    }

    pub fn create_session(&self, name: &str, cwd: &str) -> Result<TerminalRef> {
        self.launch_terminal()?.create_session(name, cwd)
    }

    /// Bring the desktop window of a pane forward where its terminal cannot;
    /// on Wayland a terminal may not raise itself. Best effort: focus moved
    /// inside it.
    fn raise(&self, backend: &dyn Backend, location: &TerminalRef) {
        if backend.persistent() {
            return;
        }
        let pid = backend
            .panes()
            .ok()
            .into_iter()
            .flatten()
            .find(|pane| Some(pane.id.as_str()) == location.pane())
            .map(|pane| pane.pid);
        if let Some(pid) = pid {
            (self.settings.raise)(pid);
        }
    }

    /// The current terminal lifetime of the default terminal; placed agents carry
    /// it as their server.
    pub fn server_key(&self) -> Result<String> {
        {
            let inventory = self.inventory.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, key)) = &inventory.server_key
                && at.elapsed() < discovery_every()
            {
                return Ok(key.clone());
            }
        }
        let Ok(terminal) = self.default_terminal() else {
            // No terminal to launch into is no reason to stop listing agents,
            // and the fallback is never cached so a newly started server shows at once.
            return Ok(self.socket.to_string_lossy().into_owned());
        };
        let key = terminal.server_key()?;
        let mut inventory = self.inventory.lock().unwrap_or_else(|e| e.into_inner());
        inventory.server_key = Some((Instant::now(), key.clone()));
        Ok(key)
    }

    /// The panes a terminal of `kind` `listed`, or while it does not answer,
    /// those it had last.
    fn or_last(&self, kind: &str, listed: Result<Vec<crate::Pane>>) -> Vec<crate::Pane> {
        match listed {
            Ok(found) => {
                self.remember_panes(kind, &found);
                found
            }
            Err(_) => self.last_panes(kind),
        }
    }

    /// What every terminal lists, each asked once. Its viewports are read
    /// before its panes, so a pane of its own that one of its clients draws in
    /// is among them.
    pub fn listings(&self) -> Vec<Listing> {
        let backends = self.backends();
        let mut listings: Vec<Listing> = backends
            .iter()
            .map(|backend| {
                let kind = backend.kind();
                let viewports = backend.viewports();
                let panes = backend.panes();
                Listing {
                    answers: viewports.is_ok() && panes.is_ok(),
                    persistent: backend.persistent(),
                    panes: self.or_last(&kind, panes),
                    viewports: viewports.unwrap_or_default(),
                    kind,
                }
            })
            .collect();
        let gone = self.gone_hosts(&backends);
        listings.extend(gone.into_iter().map(|(kind, panes)| Listing {
            answers: false,
            persistent: kind == crate::TMUX,
            panes,
            viewports: Vec::new(),
            kind,
        }));
        listings
    }

    /// Every pane of every terminal, without agents placed in them.
    pub fn panes<A>(&self) -> Result<Vec<Pane<A>>> {
        let backends = self.backends();
        let mut panes = Vec::new();
        let mut viewports = Vec::new();
        for backend in &backends {
            let kind = backend.kind();
            let found = self.or_last(&kind, backend.panes());
            if backends.len() > 1 {
                viewports.extend(
                    backend
                        .viewports()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|viewport| (kind.clone(), viewport.pid)),
                );
            }
            panes.extend(found.into_iter().map(|pane| (kind.clone(), pane)));
        }
        // A terminal gone from the sockets still shows until it has been gone a while.
        for (kind, found) in self.gone_hosts(&backends) {
            panes.extend(found.into_iter().map(|pane| (kind.clone(), pane)));
        }
        // A window whose foreground is another terminal's client is that client,
        // already listed through that terminal; its shell is nothing to choose.
        // Each viewport's ancestry is read once, not once per pane.
        let ancestries: Vec<(String, std::collections::HashSet<u32>)> = viewports
            .into_iter()
            .map(|(viewer, pid)| (viewer, ancestry(pid)))
            .collect();
        Ok(panes
            .into_iter()
            .filter(|(kind, pane)| {
                pane.pid == 0
                    || !ancestries
                        .iter()
                        .any(|(viewer, chain)| viewer != kind && chain.contains(&pane.pid))
            })
            .map(|(_, pane)| pane.empty())
            .collect())
    }

    /// Every terminal's sessions, with the default terminal's lifetime; an unreachable
    /// terminal has none to offer. Each session names its own lifetime.
    pub fn sessions(&self) -> Result<(String, Vec<Session>)> {
        let server = self.server_key()?;
        let default = self.default_terminal().ok();
        let kind = default.as_ref().map(|terminal| terminal.kind());
        let mut sessions = match default {
            Some(terminal) => terminal.sessions()?.1,
            None => Vec::new(),
        };
        for backend in self.backends() {
            if Some(backend.kind()) != kind
                && let Ok((_, found)) = backend.sessions()
            {
                sessions.extend(found);
            }
        }
        Ok((server, sessions))
    }

    pub fn capture<A>(&self, pane: &Pane<A>, lines: u32) -> Result<String> {
        self.terminal_of(&pane.server)?
            .capture(&pane.location(), lines)
    }

    pub fn screen<A>(&self, pane: &Pane<A>) -> Result<Screen> {
        self.screen_at(&pane.location())
    }

    /// What changes when someone types into pane `id` of `server` or who
    /// shows `pane` changes: one ask of its terminal.
    pub fn input_activity<A>(&self, server: &str, id: &str, pane: &Pane<A>) -> Result<String> {
        self.terminal_of(server)?
            .input_activity(server, id, &pane.location())
    }

    pub fn input_revisions(&self) -> String {
        self.backends()
            .iter()
            .map(|backend| backend.input_revisions())
            .collect()
    }

    fn remember_panes(&self, kind: &str, panes: &[crate::Pane]) {
        let mut inventory = self
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        inventory
            .panes
            .insert(kind.to_owned(), (Instant::now(), panes.to_vec()));
        note_hosts(
            &mut inventory,
            kind,
            panes.iter().map(|pane| pane.server.as_str()),
        );
    }

    /// The host processes of `kind` its plugin has named, by listing their
    /// panes or as the hosts it knows (asked now), each while that same
    /// process runs: what it reaches, not every process of that program, such
    /// as a Kitty that does not listen for it. `None` while its plugin has
    /// named none since this worker started, as before it first answers.
    pub fn reported_hosts(&self, kind: &str) -> Option<Vec<u32>> {
        let named: Vec<Vec<String>> = self
            .backends()
            .iter()
            .filter(|backend| backend.kind() == kind)
            .filter_map(|backend| backend.hosts().ok())
            .collect();
        let mut inventory = self
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for servers in &named {
            note_hosts(&mut inventory, kind, servers.iter().map(String::as_str));
        }
        let hosts = inventory.hosts.get(kind)?;
        Some(
            hosts
                .iter()
                .filter(|(pid, start)| vendetta_protocol_rt::process::process_start(*pid) == *start)
                .map(|(pid, _)| *pid)
                .collect(),
        )
    }

    /// Drops the panes kept past [`PANES_OUTLIVE`], which no read uses again:
    /// an idle connection's copy.
    pub fn forget_old_panes(&self) {
        self.inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .panes
            .retain(|_, (at, _)| at.elapsed() < PANES_OUTLIVE);
    }

    fn last_panes(&self, kind: &str) -> Vec<crate::Pane> {
        let inventory = self
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        inventory
            .panes
            .get(kind)
            .filter(|(at, _)| at.elapsed() < PANES_OUTLIVE)
            .map(|(_, panes)| panes.clone())
            .unwrap_or_default()
    }

    fn gone_hosts(&self, running: &[Arc<dyn Backend>]) -> Vec<(String, Vec<crate::Pane>)> {
        let inventory = self
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        inventory
            .panes
            .iter()
            .filter(|(kind, (at, _))| {
                at.elapsed() < PANES_OUTLIVE
                    && !running.iter().any(|backend| backend.kind() == **kind)
            })
            .map(|(kind, (_, panes))| (kind.clone(), panes.clone()))
            .collect()
    }

    pub fn destination_terminal(
        &self,
        destination: &LaunchDestination<'_>,
    ) -> Result<Arc<dyn Backend>> {
        match destination {
            LaunchDestination::Existing { server, .. } => self.terminal_of(server),
            LaunchDestination::New { .. } => self.launch_terminal(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_that_never_answers_holds_no_reader_nor_a_check_begun_before_its_discovery() {
        use std::{fs, os::unix::fs::DirBuilderExt};
        let directory = tempfile::tempdir().unwrap();
        let instance = vendetta_instance::Instance::new("hung terminal");
        for (variable, folder) in [("XDG_RUNTIME_DIR", "run"), ("XDG_STATE_HOME", "state")] {
            let folder = directory.path().join(folder);
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(&folder)
                .unwrap();
            instance.set_var(variable, folder);
        }
        // Long beside the one read made while a discovery runs.
        instance.set_var("VENDETTA_TEST_TERMINAL_DISCOVERY_BY_MS", "1000");
        let _entered = instance.enter();
        let terminals = Terminals::new(
            directory.path().join("tmux.sock"),
            Settings {
                default_kind: Box::new(|| crate::TMUX.to_owned()),
                raise: Box::new(|_| {}),
                discover: true,
                expected: Box::new(|_| false),
                local: Vec::new(),
            },
        );
        let last = || {
            *terminals
                .discovery
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let checked = || {
            terminals
                .inventory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .checked
        };
        assert!(terminals.backends().is_empty());
        assert!(last().is_some());

        // Accepts into its backlog, never reads: every hello waits out its deadline.
        let socket = crate::rpc::shared_socket("hung").unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(socket.parent().unwrap())
            .unwrap();
        let hung = std::os::unix::net::UnixListener::bind(&socket).unwrap();

        // One under way on another thread holds no reader whose is due: the
        // read is done while that discovery still runs.
        let began = Instant::now();
        let discovering = terminals.clone();
        let other = vendetta_instance::spawn(move || discovering.rediscover_since(Instant::now()));
        while terminals.discovery.0.try_lock().is_ok() {
            std::thread::yield_now();
        }
        terminals
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .checked = Some(began - discovery_every());
        assert!(terminals.backends().is_empty());
        assert!(
            terminals.discovery.0.try_lock().is_err(),
            "the read waited for the discovery"
        );
        other.join().unwrap();
        // Cut short by the hung socket, it still serves a check begun before
        // it: that check waits for no other.
        let ran = last().unwrap();
        assert!(ran >= began && checked() == Some(ran));
        terminals.rediscover_since(began);
        assert_eq!(checked(), Some(ran), "skipped");
        // A check begun after it runs one of its own.
        let since = Instant::now();
        terminals.rediscover_since(since);
        assert!(last().is_some_and(|at| at >= since), "it ran again");
        drop(hung);
    }

    #[test]
    fn a_launch_waits_only_for_a_terminal_that_is_configured_and_starting() {
        let tries = std::cell::Cell::new(0);
        let starts_on_third = || {
            tries.set(tries.get() + 1);
            if tries.get() < 3 {
                anyhow::bail!("The tmux terminal is not running")
            }
            Ok(tries.get())
        };
        assert_eq!(
            while_starting(true, Duration::from_secs(5), starts_on_third).unwrap(),
            3
        );
        // One not configured is refused at once.
        tries.set(0);
        assert!(while_starting(false, Duration::from_secs(5), starts_on_third).is_err());
        assert_eq!(tries.get(), 1);
        // One that never comes is refused once the window ends.
        let began = Instant::now();
        let never = || -> Result<()> { anyhow::bail!("The tmux terminal is not running") };
        let refused = while_starting(true, Duration::from_millis(500), never).unwrap_err();
        assert!(refused.to_string().contains("not running"));
        assert!((Duration::from_millis(500)..Duration::from_secs(3)).contains(&began.elapsed()));
    }

    #[test]
    fn an_ancestry_holds_what_descendant_finds() {
        let me = std::process::id();
        let mut child = vendetta_instance::command("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let chain = ancestry(child.id());
        for pid in [child.id(), me, std::os::unix::process::parent_id()] {
            assert!(chain.contains(&pid), "{pid} missing from {chain:?}");
            assert!(vendetta_protocol_rt::process::descendant(child.id(), pid));
        }
        assert!(!ancestry(me).contains(&child.id()));
        assert!(!vendetta_protocol_rt::process::descendant(me, child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_kind_reports_every_host_its_plugin_named_while_each_runs() {
        let terminals = Terminals::new(
            PathBuf::from("/tmp/no-such-tmux.sock"),
            Settings {
                default_kind: Box::new(|| crate::TMUX.to_owned()),
                raise: Box::new(|_| {}),
                discover: false,
                expected: Box::new(|_| false),
                local: Vec::new(),
            },
        );
        let me = std::process::id();
        let start = vendetta_protocol_rt::process::process_start(me);
        let pane = |server: String| crate::Pane {
            server,
            session: "$1".into(),
            session_name: "p".into(),
            managed_project: None,
            attached: true,
            activity: 0,
            window: "@1".into(),
            window_index: 0,
            window_name: "w".into(),
            window_active: true,
            id: "%1".into(),
            index: 0,
            active: true,
            pid: 7,
            command: "fish".into(),
            title: "t".into(),
            title_fixed: false,
            cwd: "/".into(),
            dead: false,
            program: None,
            agents: vec![],
        };
        // Its plugin has named none yet.
        assert_eq!(terminals.reported_hosts("kitty"), None);
        // This process as a Kitty, and a pid reused since it was listed.
        terminals.remember_panes(
            "kitty",
            &[
                pane(format!("kitty:/run/k.sock,{me},{start},boot")),
                pane(format!("kitty:/run/k.sock,{me},{start},boot")),
                pane(format!("kitty:/run/j.sock,{me},9{start},boot")),
            ],
        );
        assert_eq!(terminals.reported_hosts("kitty"), Some(vec![me]));
        assert_eq!(terminals.reported_hosts(crate::TMUX), None);
        // A listing without it, as when it is too busy to answer its plugin:
        // still reported while it runs.
        terminals.remember_panes("kitty", &[]);
        assert_eq!(terminals.reported_hosts("kitty"), Some(vec![me]));
        // Ended: dropped once another is named.
        let mut child = vendetta_instance::command("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let other = child.id();
        let other_start = vendetta_protocol_rt::process::process_start(other);
        child.kill().unwrap();
        child.wait().unwrap();
        let mut inventory = terminals
            .inventory
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        inventory
            .hosts
            .get_mut("kitty")
            .unwrap()
            .push((other, other_start));
        let parent = std::os::unix::process::parent_id();
        let parent_start = vendetta_protocol_rt::process::process_start(parent);
        note_hosts(
            &mut inventory,
            "kitty",
            [format!("kitty:/run/m.sock,{parent},{parent_start},boot").as_str()].into_iter(),
        );
        assert_eq!(
            inventory.hosts["kitty"],
            vec![(me, start.clone()), (parent, parent_start)]
        );
    }

    #[test]
    fn server_key_fallback_is_not_cached_and_clears_on_rediscovery() {
        let socket = PathBuf::from("/tmp/no-such-tmux.sock");
        let terminals = Terminals::new(
            socket.clone(),
            Settings {
                default_kind: Box::new(|| crate::TMUX.to_owned()),
                raise: Box::new(|_| {}),
                discover: false,
                expected: Box::new(|_| false),
                local: Vec::new(),
            },
        );
        // Fallback when no terminal runs is never cached.
        assert_eq!(terminals.server_key().unwrap(), socket.to_string_lossy());
        assert!(
            terminals
                .inventory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .server_key
                .is_none()
        );
        // A cached key clears when terminal discovery runs again (e.g. reconnect).
        {
            let mut inventory = terminals
                .inventory
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            inventory.server_key = Some((Instant::now(), "stale,1".to_owned()));
            inventory.checked = None;
        }
        let _ = terminals.backends();
        assert!(
            terminals
                .inventory
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .server_key
                .is_none()
        );
    }
}
