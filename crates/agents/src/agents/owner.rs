//! Who the owner is: a caller no agent of this worker's runs (rule 1), on a
//! terminal a person is looking at (rule 2). Supervised plugins and a
//! sandbox's link are the owner's by how they were started, checked apart.
//! Same-user processes are never a security boundary; this keeps agents from
//! owner rights by accident or quietly, and anything that passes shows on
//! the owner's screen.
use crate::terminals::terminal::{Terminals, Viewer, Viewport};
use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

/// Why a caller is not the owner, and what to do instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The calling process has ended.
    Gone,
    /// An agent of this worker's runs the caller.
    Agent { pid: u32, provider: String },
    /// The caller has no controlling terminal.
    NoTerminal,
    /// Its terminal is a host's pane no owner's viewport shows.
    HiddenPane,
    /// Its terminal floats over a host no owner's viewport shows.
    NoViewer,
    /// Only clients whose own terminal does not show, as the first says why,
    /// show its terminal.
    UnseenClient(Box<Refusal>),
    /// An agent's process draws its terminal.
    AgentTerminal { pid: u32 },
    /// Nothing that draws its terminal was found.
    UnknownTerminal,
    /// A terminal whose plugin is configured to run (`kind`: the configured
    /// tmux server, or the program of that name) draws its terminal, and
    /// that plugin does not answer.
    HostNotAnswering { kind: String },
    /// Such a terminal draws its terminal, and its plugin lists no pane it
    /// matches.
    UnlistedPane { kind: String },
    /// A tmux server draws its terminal, and none listens on the configured
    /// tmux socket, as when its file was removed while the server runs on.
    NoTmuxListening,
    /// Over ssh from this host, from an `ssh` process not found.
    LocalSsh,
    /// An in-process control: the worker acting for itself.
    Worker,
}

/// Who the owner is on one control.
#[derive(Clone)]
pub enum Owner {
    /// Always: a link whose other end checked already, or a sandbox's link.
    Always,
    /// As this connection's caller passes the rules.
    Gate(std::sync::Arc<Gate>),
}

const ELSEWHERE: &str = "the chooser or the Vendetta app";

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gone => write!(f, "the calling process has ended"),
            Self::Agent { pid, provider } => write!(
                f,
                "an agent ({provider}, pid {pid}) runs this process; ask the owner to do it from {ELSEWHERE}"
            ),
            Self::NoTerminal => write!(
                f,
                "this process has no terminal, as one started in the background (tmux run-shell -b, setsid, nohup after logout, cron, a timer) has none; run it from a terminal you can see, or use {ELSEWHERE}"
            ),
            Self::HiddenPane => write!(
                f,
                "its terminal is a pane no client of yours shows, such as a detached tmux window or session or a background Kitty tab; show that window and try again, or use {ELSEWHERE}"
            ),
            Self::NoViewer => write!(
                f,
                "its terminal is a popup of a terminal no client of yours is attached to; attach to it and try again, or use {ELSEWHERE}"
            ),
            Self::UnseenClient(why) => write!(
                f,
                "the terminal client that shows its terminal is not in sight itself: {why}"
            ),
            Self::AgentTerminal { pid } => write!(
                f,
                "an agent's process (pid {pid}) draws its terminal; run it from a terminal of your own, or use {ELSEWHERE}"
            ),
            Self::UnknownTerminal => write!(
                f,
                "no terminal or multiplexer could be found drawing its terminal; run it from a terminal you can see, or use {ELSEWHERE}"
            ),
            Self::HostNotAnswering { kind } => write!(
                f,
                "its terminal is a {kind} pane, and Vendetta's terminal plugin for {kind} is not answering, so whether a client of yours shows it cannot be told; try again shortly, or use {ELSEWHERE}"
            ),
            Self::NoTmuxListening => write!(
                f,
                "its terminal is a tmux pane, and no tmux server listens on the socket Vendetta is configured for, as when that socket's file was removed while its server runs on, so whether a client of yours shows the pane cannot be told; restart that tmux server, or use {ELSEWHERE}"
            ),
            Self::UnlistedPane { kind } => write!(
                f,
                "its terminal is a {kind} pane that matches none of the panes Vendetta's {kind} plugin lists, as when the process that opened the pane has ended while another still runs in it; run it from a new pane, or use {ELSEWHERE}"
            ),
            Self::LocalSsh => write!(
                f,
                "it runs over ssh from this host, and the ssh process that connected cannot be found; run it from a terminal you can see, or use {ELSEWHERE}"
            ),
            Self::Worker => write!(f, "Vendetta acts here for itself, not for the owner"),
        }
    }
}

type Processes = HashMap<u32, (u32, String)>;

/// Rule 1: the agent of this worker's among `pid` and its ancestors. A
/// provider whose environment names another state directory is another
/// worker's, as an owned test's are; the walk goes on past it.
pub(crate) fn agent_among(pid: u32, processes: &Processes) -> Option<(u32, String)> {
    let state = vendetta_protocol_rt::state_directory();
    agent_among_with(pid, processes, |pid, name| {
        let command_line = vendetta_protocol_rt::process::command_line(pid).unwrap_or_default();
        let harness = crate::agents::harness::detect::harness(name, &command_line)?;
        let environment = vendetta_protocol_rt::process::environment(pid).unwrap_or_default();
        (!elsewhere(&environment, &state)).then(|| harness.id().to_string())
    })
}

fn elsewhere(environment: &[u8], state: &Path) -> bool {
    vendetta_protocol_rt::state_directory_of(environment).is_some_and(|theirs| theirs != state)
}

fn agent_among_with(
    pid: u32,
    processes: &Processes,
    agent: impl Fn(u32, &str) -> Option<String>,
) -> Option<(u32, String)> {
    let mut current = pid;
    for _ in 0..128 {
        let (parent, name) = processes.get(&current)?;
        if let Some(provider) = agent(current, name) {
            return Some((current, provider));
        }
        if *parent <= 1 || *parent == current {
            return None;
        }
        current = *parent;
    }
    None
}

/// How long the configured tmux server's socket is given to accept the
/// connection that names its listener.
const LISTENER_BY: std::time::Duration = std::time::Duration::from_secs(1);

/// What the hosts answered during one check: each is asked once, however many
/// terminals the check judges.
#[derive(Default)]
struct Hosts {
    /// The configured tmux socket's listener; `None` when it cannot be told.
    listener: OnceCell<Option<Option<u32>>>,
    /// [`Terminals::reported_hosts`] by kind.
    reported: RefCell<HashMap<String, Option<Vec<u32>>>>,
}

/// The refusal for a terminal `holders` hold that no listed pane matched,
/// from what the worker sees now: [`unlisted_refusal`].
fn unlisted_terminal(
    terminals: &Terminals,
    holders: &[u32],
    processes: &Processes,
    hosts: &Hosts,
) -> Option<Refusal> {
    let socket = terminals.socket();
    unlisted_refusal(
        holders,
        |holder| processes.get(&holder).map(|(_, name)| name.as_str()),
        &crate::agents::terminal::plugin_kinds(),
        || {
            hosts
                .listener
                .get_or_init(|| listener(socket).ok())
                .ok_or_else(|| std::io::Error::other("its listener cannot be told"))
        },
        |holder| {
            vendetta_protocol_rt::process::listening_paths(holder)
                .map(|paths| paths.iter().any(|path| same_socket(path, socket)))
        },
        |kind| {
            hosts
                .reported
                .borrow_mut()
                .entry(kind.to_owned())
                .or_insert_with(|| terminals.reported_hosts(kind))
                .clone()
        },
        |kind| {
            terminals
                .backends()
                .iter()
                .any(|backend| backend.kind() == kind)
        },
    )
}

/// Whether socket paths `a` and `b` name the same place, though the file
/// itself may be gone.
fn same_socket(a: &Path, b: &Path) -> bool {
    let place = |path: &Path| {
        path.parent()
            .and_then(|parent| parent.canonicalize().ok())
            .zip(path.file_name())
            .map(|(parent, name)| parent.join(name))
            .unwrap_or_else(|| path.to_owned())
    };
    place(a) == place(b)
}

/// The refusal for a terminal `holders` hold that no listed pane matched,
/// when one of them is a host whose plugin is configured to run (`kinds`):
/// for tmux, the configured server, which listens on the configured socket
/// (`tmux_listener`), or, while none does, still listens on its removed path
/// (`on_configured_path`; a tmux holder (`tmux`) when that cannot be told);
/// for another kind, a host process its plugin reported (`reported`), or,
/// while it has reported none since the worker started, any process of the
/// program it is named for (`program`), such as `kitty`. Its refusal says
/// whether its plugin answers (`answering`). None for any other holder, such
/// as another tmux server or a Kitty its plugin does not reach: that is judged
/// by its holder, as a terminal outside every host is.
fn unlisted_refusal<'a>(
    holders: &[u32],
    program: impl Fn(u32) -> Option<&'a str>,
    kinds: &[String],
    tmux_listener: impl FnOnce() -> std::io::Result<Option<u32>>,
    on_configured_path: impl Fn(u32) -> Option<bool>,
    reported: impl Fn(&str) -> Option<Vec<u32>>,
    answering: impl Fn(&str) -> bool,
) -> Option<Refusal> {
    let refusal = |kind: &str| {
        let kind = kind.to_owned();
        Some(if answering(&kind) {
            Refusal::UnlistedPane { kind }
        } else {
            Refusal::HostNotAnswering { kind }
        })
    };
    if kinds.iter().any(|kind| kind == vendetta_terminal::TMUX) {
        // tmux's server names itself `tmux: server`.
        let mut servers = holders.iter().copied().filter(|holder| {
            program(*holder).is_some_and(|name| name.starts_with(vendetta_terminal::TMUX))
        });
        match tmux_listener() {
            Ok(Some(server)) if holders.contains(&server) => {
                return refusal(vendetta_terminal::TMUX);
            }
            Ok(Some(_)) => {}
            // Nothing listens on the configured socket: its server may run on
            // with the file removed, which its plugin cannot reach either.
            Ok(None) if servers.any(|server| on_configured_path(server) != Some(false)) => {
                return Some(Refusal::NoTmuxListening);
            }
            Ok(None) => {}
            // Where its listener cannot be told, any tmux server is taken for it.
            Err(_) if servers.next().is_some() => return refusal(vendetta_terminal::TMUX),
            Err(_) => {}
        }
    }
    kinds
        .iter()
        .filter(|kind| *kind != vendetta_terminal::TMUX)
        .find(|kind| match reported(kind) {
            Some(hosts) => holders.iter().any(|holder| hosts.contains(holder)),
            None => holders
                .iter()
                .any(|holder| program(*holder) == Some(kind.as_str())),
        })
        .and_then(|kind| refusal(kind))
}

/// The process listening on `socket`, as the kernel recorded it when it
/// listened, whatever path or namespace it bound in; none when nothing
/// listens there, or the file is gone.
fn listener(socket: &Path) -> std::io::Result<Option<u32>> {
    let deadline = std::time::Instant::now() + LISTENER_BY;
    match vendetta_protocol_rt::bounded::connect(socket, deadline) {
        Ok(stream) => vendetta_protocol_rt::process::peer(&stream)
            .map(|(pid, _)| Some(pid))
            .map_err(std::io::Error::other),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// A host's pane as rule 2 needs it: its terminal and the process that
/// started it, the host's server.
#[derive(Clone, Debug)]
pub struct PaneTerminal {
    pub id: String,
    pub window: String,
    pub tty: Option<u64>,
    pub server: u32,
}

/// What rule 2 finds of one terminal.
#[derive(Debug, PartialEq, Eq)]
pub enum Sight {
    Shown,
    Refused(Refusal),
    /// Only clients show it, by their processes: it shows while the terminal
    /// any of them draws in does, and is refused so while none does.
    Clients(Vec<u32>, Refusal),
    /// An ssh session from this host draws it: it shows as the terminal of
    /// this `ssh` process does.
    Ssh(u32),
}

/// Rule 2 for one terminal, `tty`. A host's pane must be
/// in a tab a viewport whose process `owner_client` accepts shows (only that
/// pane, when it zooms); a terminal a host's server draws but no pane is,
/// a popup, needs such a viewport of that server; one no listed pane
/// matches is refused as `unlisted` says, as the configured tmux server's is;
/// any other terminal needs every process
/// holding it (`holders`, asked only then) to be no agent's. A viewport that
/// is a window its host draws shows it; one that is a client does as its own
/// terminal does ([`follow`]).
pub fn shown(
    tty: u64,
    panes: &[PaneTerminal],
    viewers: &[Viewer],
    holders: impl FnOnce() -> Vec<u32>,
    owner_client: impl Fn(u32) -> bool,
    unlisted: impl FnOnce(&[u32]) -> Option<Refusal>,
) -> Sight {
    let seen_by = |shows: &dyn Fn(&Viewport) -> bool, refusal: Refusal| {
        let mut clients = Vec::new();
        for Viewer { viewport, client } in viewers {
            if viewport.hidden || !shows(viewport) || !owner_client(viewport.pid) {
                continue;
            }
            if !client {
                return Sight::Shown;
            }
            clients.push(viewport.pid);
        }
        Sight::Clients(clients, refusal)
    };
    if let Some(pane) = panes.iter().find(|pane| pane.tty == Some(tty)) {
        return seen_by(
            &|viewport| {
                viewport.window == pane.window && (!viewport.zoomed || viewport.pane == pane.id)
            },
            Refusal::HiddenPane,
        );
    }
    let holders = holders();
    if holders.is_empty() {
        return Sight::Refused(Refusal::UnknownTerminal);
    }
    if let Some(server) = holders
        .iter()
        .find(|holder| panes.iter().any(|pane| pane.server == **holder))
    {
        return seen_by(
            &|viewport| {
                panes
                    .iter()
                    .any(|pane| pane.id == viewport.pane && pane.server == *server)
            },
            Refusal::NoViewer,
        );
    }
    // A pane of the configured tmux server no terminal plugin lists: what
    // shows it is unknown.
    if let Some(refusal) = unlisted(&holders) {
        return Sight::Refused(refusal);
    }
    match holders.iter().find(|holder| !owner_client(**holder)) {
        Some(pid) => Sight::Refused(Refusal::AgentTerminal { pid: *pid }),
        None => Sight::Shown,
    }
}

/// A process whose terminal rule 2 judges.
#[derive(Clone, Copy, Debug)]
struct Watched {
    pid: u32,
    /// Whether it is a terminal's client, judged by the terminal it draws in.
    client: bool,
    /// Whether a client was followed to it.
    behind: bool,
    /// The local ssh connections followed back to it.
    hops: usize,
}

/// How many terminals deep rule 2 looks, each showing the one before: more
/// than anyone nests. One deeper counts as not shown.
const DEPTH: usize = 8;

/// Rule 2 from process `pid` on: whether its terminal shows by itself, or
/// through clients and ssh connections to one that does. `terminal` is the
/// terminal of a process, `sight` what rule 2 finds of it. The nearest are
/// judged first and each terminal once, so clients that only show each other
/// show nothing.
fn follow(
    pid: u32,
    terminal: impl Fn(Watched) -> Result<u64, Refusal>,
    sight: impl Fn(Watched, u64) -> Sight,
) -> Result<(), Refusal> {
    let mut judged = HashSet::new();
    let mut level = vec![Watched {
        pid,
        client: false,
        behind: false,
        hops: 0,
    }];
    // Why the caller's terminal is refused, and the first client behind it.
    let (mut refusal, mut unseen) = (None, None);
    for _ in 0..DEPTH {
        let mut next = Vec::new();
        for watched in level {
            let found = match terminal(watched) {
                Ok(tty) if !judged.insert(tty) => continue,
                Ok(tty) => sight(watched, tty),
                Err(refusal) => Sight::Refused(refusal),
            };
            let why = match found {
                Sight::Shown => return Ok(()),
                Sight::Refused(why) => why,
                Sight::Clients(clients, why) => {
                    next.extend(clients.into_iter().map(|pid| Watched {
                        pid,
                        client: true,
                        behind: true,
                        ..watched
                    }));
                    why
                }
                Sight::Ssh(pid) => {
                    next.push(Watched {
                        pid,
                        client: false,
                        hops: watched.hops + 1,
                        ..watched
                    });
                    continue;
                }
            };
            let first = if watched.behind {
                &mut unseen
            } else {
                &mut refusal
            };
            first.get_or_insert(why);
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    Err(match (refusal, unseen) {
        (Some(_), Some(why)) => Refusal::UnseenClient(Box::new(why)),
        (Some(why), None) => why,
        // Only an ssh connection was found, back to a terminal judged already.
        (None, _) => Refusal::LocalSsh,
    })
}

/// One connection's caller, as the owner: checked at its first owner call,
/// and again at each later one until granted; kept once granted.
pub struct Gate {
    pid: u32,
    start: String,
    granted: AtomicBool,
}

impl Gate {
    pub fn new(pid: u32) -> Self {
        Self {
            pid,
            start: vendetta_protocol_rt::process::process_start(pid),
            granted: AtomicBool::new(false),
        }
    }

    fn alive(&self) -> bool {
        !self.start.is_empty()
            && vendetta_protocol_rt::process::process_start(self.pid) == self.start
    }

    /// Rule 1 alone: no agent of this worker's runs the caller.
    pub fn not_agent(&self) -> Result<(), Refusal> {
        if !self.alive() {
            return Err(Refusal::Gone);
        }
        let processes = crate::agents::discovery::processes();
        match agent_among(self.pid, &processes) {
            Some((pid, provider)) => Err(Refusal::Agent { pid, provider }),
            None => Ok(()),
        }
    }

    /// Whether the caller is the schedule worker of this state directory, as
    /// its record says.
    pub fn scheduler(&self) -> bool {
        self.alive() && vendetta_scheduler::is_worker(self.pid)
    }

    /// Rules 1 and 2.
    pub fn owner(&self, terminals: &Terminals) -> Result<(), Refusal> {
        if self.granted.load(Ordering::Acquire) {
            return Ok(());
        }
        if !self.alive() {
            return Err(Refusal::Gone);
        }
        owner_of(self.pid, terminals)?;
        self.granted.store(true, Ordering::Release);
        Ok(())
    }
}

/// How many local ssh hops back rule 2 follows to a terminal it can judge.
const SSH_HOPS: usize = 3;

/// Rules 1 and 2 for `pid`. A terminal an ssh session draws, whose holder
/// root's sshd hides, is the owner's when its connection comes from another
/// host; from this one, the `ssh` process that made it is judged instead,
/// so an agent's `ssh localhost` is still an agent's. A client's terminal
/// whose holder is hidden otherwise is shown only when no process of this
/// user's could have made it, as a login service's or, inside a container,
/// the one its host opened; one that cannot be read is not.
fn owner_of(pid: u32, terminals: &Terminals) -> Result<(), Refusal> {
    use vendetta_protocol_rt::process;
    let processes = crate::agents::discovery::processes();
    let not_agent = |pid| match agent_among(pid, &processes) {
        Some((pid, provider)) => Err(Refusal::Agent { pid, provider }),
        None => Ok(()),
    };
    not_agent(pid)?;
    let tty = process::controlling_terminal(pid).ok_or(Refusal::NoTerminal)?;
    let began = std::time::Instant::now();
    let listed = || {
        let listing = terminals.listing();
        let panes: Vec<PaneTerminal> = listing
            .panes
            .into_iter()
            .map(|pane| PaneTerminal {
                tty: process::controlling_terminal(pane.pid),
                server: processes.get(&pane.pid).map_or(0, |(parent, _)| *parent),
                id: pane.id,
                window: pane.window,
            })
            .collect();
        (panes, listing.viewers)
    };
    let (mut panes, mut viewers) = listed();
    // A pane of a terminal the shared inventory has not found yet would read
    // as a terminal outside every host: unless the caller's is a listed pane,
    // the terminals are found again, once for every check begun before.
    if !panes.iter().any(|pane| pane.tty == Some(tty)) {
        terminals.rediscover_since(began);
        (panes, viewers) = listed();
    }
    let hosts = Hosts::default();
    follow(
        pid,
        |watched| {
            if watched.client {
                return process::input_terminal(watched.pid).ok_or(Refusal::UnknownTerminal);
            }
            not_agent(watched.pid)?;
            process::controlling_terminal(watched.pid).ok_or(Refusal::NoTerminal)
        },
        |Watched {
             pid, client, hops, ..
         },
         tty| {
            let found = shown(
                tty,
                &panes,
                &viewers,
                || process::terminal_holders(pid, tty),
                |pid| pid > 1 && agent_among(pid, &processes).is_none(),
                |holders| unlisted_terminal(terminals, holders, &processes, &hosts),
            );
            // What made a process's session made its controlling terminal,
            // not another one it draws in.
            if found != Sight::Refused(Refusal::UnknownTerminal)
                || process::controlling_terminal(pid) != Some(tty)
            {
                return found;
            }
            match process::ssh_client(pid) {
                None if client && process::session_from_outside(pid) => Sight::Shown,
                made => over_ssh(made, hops),
            }
        },
    )
}

/// Rule 2 for a terminal whose holder is hidden, by the ssh session that
/// made it, if any.
fn over_ssh(client: Option<vendetta_protocol_rt::process::SshClient>, hops: usize) -> Sight {
    use vendetta_protocol_rt::process::SshClient;
    match client {
        None => Sight::Refused(Refusal::UnknownTerminal),
        Some(SshClient::Remote) => Sight::Shown,
        Some(SshClient::Local(Some(pid))) if hops < SSH_HOPS => Sight::Ssh(pid),
        Some(SshClient::Local(_)) => Sight::Refused(Refusal::LocalSsh),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: &str, window: &str, tty: u64, server: u32) -> PaneTerminal {
        PaneTerminal {
            id: id.into(),
            window: window.into(),
            tty: Some(tty),
            server,
        }
    }

    fn viewport(pid: u32, window: &str, pane: &str, zoomed: bool) -> Viewport {
        Viewport {
            id: format!("/dev/pts/{pid}"),
            pid,
            pane: pane.into(),
            window: window.into(),
            zoomed,
            ..Viewport::default()
        }
    }

    // A tmux server (pid 10) with a shown window @1 (%1, %2) and a detached
    // window @2 (%3), a Kitty (pid 20) with an active tab and a background one.
    fn panes() -> Vec<PaneTerminal> {
        vec![
            pane("%1", "@1", 101, 10),
            pane("%2", "@1", 102, 10),
            pane("%3", "@2", 103, 10),
            pane("k:20_1", "t:20_1", 201, 20),
            pane("k:20_2", "t:20_2", 202, 20),
        ]
    }

    const AGENT: u32 = 666;
    /// The configured tmux server, whose plugin does not answer.
    const CONFIGURED_TMUX: u32 = 50;
    const OWNER_CLIENT: u32 = 30;

    fn owner_client(pid: u32) -> bool {
        pid != AGENT
    }

    /// The check of a caller on `tty`, held by `holders`; every client draws
    /// in a plain terminal of its own.
    fn check(tty: u64, viewports: &[Viewport], holders: Vec<u32>) -> Result<(), Refusal> {
        check_among(tty, &panes(), viewports, holders, &|pid| {
            Some((u64::from(pid) + 9000, Drawn::By(vec![400])))
        })
    }

    /// What draws a client's terminal, where no listed pane is it.
    #[derive(Clone)]
    enum Drawn {
        By(Vec<u32>),
        /// The local `ssh` process of this pid, itself on that terminal.
        Ssh(u32, u64),
    }

    /// The check of a caller on `tty`, held by `holders`, among `panes`;
    /// `clients` gives a client's terminal and what draws it. Kitty's
    /// viewports are its windows, every other a client.
    fn check_among(
        tty: u64,
        panes: &[PaneTerminal],
        viewports: &[Viewport],
        holders: Vec<u32>,
        clients: &dyn Fn(u32) -> Option<(u64, Drawn)>,
    ) -> Result<(), Refusal> {
        const CALLER: u32 = 7777;
        let viewers: Vec<Viewer> = viewports
            .iter()
            .map(|viewport| Viewer {
                viewport: viewport.clone(),
                client: !viewport.window.starts_with("t:"),
            })
            .collect();
        follow(
            CALLER,
            |watched| match watched {
                Watched { pid: CALLER, .. } => Ok(tty),
                Watched {
                    pid, client: true, ..
                } => clients(pid)
                    .map(|(tty, _)| tty)
                    .ok_or(Refusal::UnknownTerminal),
                Watched { pid: AGENT, .. } => Err(Refusal::Agent {
                    pid: AGENT,
                    provider: "claude".into(),
                }),
                // An `ssh` process: on the terminal the client it serves says.
                Watched { pid, .. } => viewports
                    .iter()
                    .find_map(|viewport| match clients(viewport.pid) {
                        Some((_, Drawn::Ssh(ssh, tty))) if ssh == pid => Some(tty),
                        _ => None,
                    })
                    .ok_or(Refusal::NoTerminal),
            },
            |watched, on| {
                let drawn = if watched.client {
                    clients(watched.pid).unwrap().1
                } else {
                    Drawn::By(holders.clone())
                };
                let holders = match &drawn {
                    Drawn::By(holders) => holders.clone(),
                    Drawn::Ssh(..) => Vec::new(),
                };
                let found = shown(
                    on,
                    panes,
                    &viewers,
                    || holders,
                    owner_client,
                    |holders| {
                        holders
                            .contains(&CONFIGURED_TMUX)
                            .then(|| Refusal::HostNotAnswering {
                                kind: "tmux".into(),
                            })
                    },
                );
                match (found, drawn) {
                    (Sight::Refused(Refusal::UnknownTerminal), Drawn::Ssh(ssh, _)) => {
                        Sight::Ssh(ssh)
                    }
                    (found, _) => found,
                }
            },
        )
    }

    /// Refused, as the client that shows the caller's terminal does not: `why`.
    fn unseen(why: Refusal) -> Result<(), Refusal> {
        Err(Refusal::UnseenClient(Box::new(why)))
    }

    /// Client 30 shows window @1, drawing in what `drawn` says; @2 has %3
    /// (tty 103), and `others` are more viewports.
    fn through(
        drawn: Option<(u64, Drawn)>,
        others: &[Viewport],
        more: &dyn Fn(u32) -> Option<(u64, Drawn)>,
    ) -> Result<(), Refusal> {
        let mut viewports = vec![viewport(OWNER_CLIENT, "@1", "%1", false)];
        viewports.extend_from_slice(others);
        check_among(101, &panes(), &viewports, vec![10], &|pid| {
            if pid == OWNER_CLIENT {
                drawn.clone()
            } else {
                more(pid)
            }
        })
    }

    #[test]
    fn a_client_shows_its_window_while_its_own_terminal_shows() {
        let plain = |_| Some((900, Drawn::By(vec![400])));
        let none = |_| None;
        // In a pane of window @2, which nobody shows, then an owner's client does.
        let pane = || Some((103, Drawn::By(vec![10])));
        assert_eq!(through(pane(), &[], &none), unseen(Refusal::HiddenPane));
        let outer = [viewport(31, "@2", "%3", false)];
        assert_eq!(through(pane(), &outer, &plain), Ok(()));
        // In a popup of the server: over a client that shows, and none other.
        let popup = || Some((150, Drawn::By(vec![10])));
        assert_eq!(through(popup(), &[], &none), unseen(Refusal::NoViewer));
        assert_eq!(through(popup(), &outer, &plain), Ok(()));
        // In a Kitty window: the tab shown, and one behind it.
        let mut tab = viewport(2001, "t:20_1", "k:20_1", false);
        let kitty = || Some((201, Drawn::By(vec![20])));
        assert_eq!(through(kitty(), &[tab.clone()], &none), Ok(()));
        tab.hidden = true;
        assert_eq!(through(kitty(), &[tab], &none), unseen(Refusal::HiddenPane));
        // In a terminal outside every host, an agent's, and the configured
        // tmux server's while its plugin does not answer.
        assert_eq!(through(plain(0), &[], &none), Ok(()));
        assert_eq!(
            through(Some((900, Drawn::By(vec![AGENT]))), &[], &none),
            unseen(Refusal::AgentTerminal { pid: AGENT })
        );
        assert_eq!(
            through(Some((900, Drawn::By(vec![CONFIGURED_TMUX]))), &[], &none),
            unseen(Refusal::HostNotAnswering {
                kind: "tmux".into()
            })
        );
    }

    #[test]
    fn a_client_whose_terminal_cannot_be_read_shows_nothing() {
        let none = |_| None;
        assert_eq!(through(None, &[], &none), unseen(Refusal::UnknownTerminal));
        assert_eq!(
            through(Some((900, Drawn::By(vec![]))), &[], &none),
            unseen(Refusal::UnknownTerminal)
        );
        // Another client of the window still does.
        let other = [viewport(31, "@1", "%1", false)];
        let plain = |_| Some((900, Drawn::By(vec![400])));
        assert_eq!(through(None, &other, &plain), Ok(()));
    }

    /// Panes %0..%`count` on ttys 100.., each alone in window @N of server 10.
    fn row(count: u64) -> Vec<PaneTerminal> {
        (0..count)
            .map(|at| pane(&format!("%{at}"), &format!("@{at}"), 100 + at, 10))
            .collect()
    }

    /// Client 3000+N shows window @N.
    fn shows(at: u64) -> Viewport {
        viewport(
            3000 + at as u32,
            &format!("@{at}"),
            &format!("%{at}"),
            false,
        )
    }

    #[test]
    fn a_chain_of_clients_shows_as_its_last_does() {
        // Client N draws in pane N+1; the last in a plain terminal, or nowhere.
        let chain = |length: u64, ends: bool| {
            let viewports: Vec<Viewport> = (0..length).map(shows).collect();
            check_among(100, &row(length), &viewports, vec![10], &|pid| {
                let next = u64::from(pid) - 3000 + 1;
                if next < length {
                    Some((100 + next, Drawn::By(vec![10])))
                } else {
                    ends.then(|| (900, Drawn::By(vec![400])))
                }
            })
        };
        assert_eq!(chain(2, true), Ok(()));
        assert_eq!(chain(2, false), unseen(Refusal::HiddenPane));
        // As deep as the bound, and one deeper.
        let deepest = DEPTH as u64 - 1;
        assert_eq!(chain(deepest, true), Ok(()));
        assert_eq!(chain(deepest + 1, true), unseen(Refusal::HiddenPane));
    }

    #[test]
    fn clients_that_only_show_each_other_show_nothing() {
        // Two servers, 10 and 11, each with a client in the other's window.
        let mut panes = row(2);
        panes[1].server = 11;
        let ring = |pid| Some((if pid == 3000 { 101 } else { 100 }, Drawn::By(vec![10])));
        let viewports = [shows(0), shows(1)];
        assert_eq!(
            check_among(100, &panes, &viewports, vec![10], &ring),
            unseen(Refusal::HiddenPane)
        );
        // A client in the window it shows.
        let own = |_| Some((100, Drawn::By(vec![10])));
        assert_eq!(
            check_among(100, &panes, &[shows(0)], vec![10], &own),
            Err(Refusal::HiddenPane)
        );
        // One of the ring shown by a client from outside it.
        let outside = [shows(0), shows(1), viewport(31, "@1", "%1", false)];
        let joined = |pid| {
            if pid == 31 {
                Some((900, Drawn::By(vec![400])))
            } else {
                ring(pid)
            }
        };
        assert_eq!(
            check_among(100, &panes, &outside, vec![10], &joined),
            Ok(())
        );
    }

    #[test]
    fn a_client_over_ssh_from_this_host_shows_as_its_ssh_process_does() {
        let none = |_| None;
        let ssh = |pid, tty| Some((900, Drawn::Ssh(pid, tty)));
        // In window @2, unseen and then seen.
        assert_eq!(
            through(ssh(500, 103), &[], &none),
            unseen(Refusal::HiddenPane)
        );
        let outer = [viewport(31, "@2", "%3", false)];
        let plain = |_| Some((901, Drawn::By(vec![400])));
        assert_eq!(through(ssh(500, 103), &outer, &plain), Ok(()));
        // An agent's is no one's, wherever it is.
        assert_eq!(
            through(ssh(AGENT, 103), &outer, &plain),
            unseen(Refusal::Agent {
                pid: AGENT,
                provider: "claude".into()
            })
        );
        // In the very window the client shows.
        assert_eq!(
            through(ssh(500, 102), &[], &none),
            unseen(Refusal::HiddenPane)
        );
    }

    #[test]
    fn a_pane_in_a_shown_window_is_the_owners() {
        let viewports = [viewport(OWNER_CLIENT, "@1", "%1", false)];
        assert_eq!(check(101, &viewports, vec![]), Ok(()));
        assert_eq!(check(102, &viewports, vec![]), Ok(()));
    }

    #[test]
    fn a_detached_window_is_not() {
        let viewports = [viewport(OWNER_CLIENT, "@1", "%1", false)];
        assert_eq!(check(103, &viewports, vec![10]), Err(Refusal::HiddenPane));
        assert_eq!(check(103, &[], vec![10]), Err(Refusal::HiddenPane));
    }

    #[test]
    fn a_zoomed_window_shows_only_its_pane() {
        let viewports = [viewport(OWNER_CLIENT, "@1", "%1", true)];
        assert_eq!(check(101, &viewports, vec![]), Ok(()));
        assert_eq!(check(102, &viewports, vec![]), Err(Refusal::HiddenPane));
    }

    #[test]
    fn a_window_only_an_agents_client_shows_is_not() {
        let viewports = [viewport(AGENT, "@1", "%1", false)];
        assert_eq!(check(101, &viewports, vec![]), Err(Refusal::HiddenPane));
    }

    #[test]
    fn a_background_kitty_tab_is_not() {
        let mut background = viewport(2002, "t:20_2", "k:20_2", false);
        background.hidden = true;
        let viewports = [viewport(2001, "t:20_1", "k:20_1", false), background];
        assert_eq!(check(201, &viewports, vec![20]), Ok(()));
        assert_eq!(check(202, &viewports, vec![20]), Err(Refusal::HiddenPane));
    }

    #[test]
    fn a_popup_needs_an_owners_client_of_its_server() {
        let owner = [viewport(OWNER_CLIENT, "@1", "%1", false)];
        assert_eq!(check(150, &owner, vec![10]), Ok(()));
        assert_eq!(check(150, &[], vec![10]), Err(Refusal::NoViewer));
        let agents = [viewport(AGENT, "@1", "%1", false)];
        assert_eq!(check(150, &agents, vec![10]), Err(Refusal::NoViewer));
        // A client of another server does not show this one's popups.
        let kitty = [viewport(2001, "t:20_1", "k:20_1", false)];
        assert_eq!(check(150, &kitty, vec![10]), Err(Refusal::NoViewer));
    }

    #[test]
    fn a_terminal_no_pane_matches_is_refused_as_its_server_says() {
        // The configured tmux server's, its plugin down: no pane of it listed, shown or not.
        let shown = [viewport(OWNER_CLIENT, "@1", "%1", false)];
        assert_eq!(
            check(500, &shown, vec![CONFIGURED_TMUX]),
            Err(Refusal::HostNotAnswering {
                kind: "tmux".into()
            })
        );
        assert_eq!(
            check(500, &[], vec![CONFIGURED_TMUX]),
            Err(Refusal::HostNotAnswering {
                kind: "tmux".into()
            })
        );
        // Another tmux server, or a terminal, outside every host is still its holder's.
        assert_eq!(check(500, &[], vec![400]), Ok(()));
    }

    /// Holders 40 (the tmux server listening on the configured socket), 41
    /// (the configured tmux server, its socket file removed), 44 (a tmux
    /// server on another socket), 45 (a tmux server whose sockets cannot be
    /// read), 42 (the Kitty its plugin reported), 46 (a Kitty it did not),
    /// 43 (`alacritty`). Kitty's plugin has named hosts unless `unheard`.
    fn unlisted(
        holders: &[u32],
        kinds: &[&str],
        listener: std::io::Result<Option<u32>>,
        answering: &[&str],
    ) -> Option<Refusal> {
        unlisted_heard(holders, kinds, listener, answering, true)
    }

    fn unlisted_heard(
        holders: &[u32],
        kinds: &[&str],
        listener: std::io::Result<Option<u32>>,
        answering: &[&str],
        heard: bool,
    ) -> Option<Refusal> {
        let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_owned()).collect();
        unlisted_refusal(
            holders,
            |pid| match pid {
                40 | 41 | 44 | 45 => Some("tmux: server"),
                42 | 46 => Some("kitty"),
                43 => Some("alacritty"),
                _ => None,
            },
            &kinds,
            || listener,
            |pid| match pid {
                40 | 41 => Some(true),
                45 => None,
                _ => Some(false),
            },
            |kind| (kind == "kitty" && heard).then(|| vec![42]),
            |kind| answering.contains(&kind),
        )
    }

    #[test]
    fn an_unlisted_terminal_a_configured_terminal_draws_is_refused_as_its_plugin_answers() {
        let tmux = || Refusal::HostNotAnswering {
            kind: "tmux".into(),
        };
        let kitty_down = Some(Refusal::HostNotAnswering {
            kind: "kitty".into(),
        });
        // A Kitty its plugin reported: the plugin not found, or found and
        // listing no such window.
        assert_eq!(unlisted(&[42], &["kitty"], Ok(None), &[]), kitty_down);
        assert_eq!(
            unlisted(&[42], &["kitty"], Ok(None), &["kitty"]),
            Some(Refusal::UnlistedPane {
                kind: "kitty".into()
            })
        );
        // A Kitty its plugin never reported, as one not listening for it,
        // another kind, or one not configured: judged by its holder.
        assert_eq!(unlisted(&[46], &["kitty"], Ok(None), &["kitty"]), None);
        assert_eq!(unlisted(&[46], &["kitty"], Ok(None), &[]), None);
        // Its plugin has named no host since the worker started, as while it
        // starts: any Kitty is refused until it does.
        assert_eq!(
            unlisted_heard(&[46], &["kitty"], Ok(None), &[], false),
            kitty_down
        );
        assert_eq!(
            unlisted_heard(&[43], &["kitty"], Ok(None), &[], false),
            None
        );
        assert_eq!(unlisted(&[42], &["tmux"], Ok(None), &[]), None);
        assert_eq!(unlisted(&[43], &["kitty", "tmux"], Ok(Some(40)), &[]), None);
        // tmux: the configured socket's listener; another server is not it.
        assert_eq!(unlisted(&[40], &["tmux"], Ok(Some(40)), &[]), Some(tmux()));
        assert_eq!(unlisted(&[44], &["tmux"], Ok(Some(40)), &[]), None);
        // None listening: the configured server with its file removed is
        // refused, and one that cannot be told apart from it; a server on
        // another socket is not.
        assert_eq!(
            unlisted(&[41], &["tmux"], Ok(None), &[]),
            Some(Refusal::NoTmuxListening)
        );
        assert_eq!(
            unlisted(&[45], &["tmux"], Ok(None), &[]),
            Some(Refusal::NoTmuxListening)
        );
        assert_eq!(unlisted(&[44], &["tmux"], Ok(None), &[]), None);
        // Its listener unknown: any tmux server is refused.
        let unknown = || Err(std::io::Error::other("cannot tell"));
        assert_eq!(unlisted(&[44], &["tmux"], unknown(), &[]), Some(tmux()));
        assert_eq!(unlisted(&[42], &["tmux"], unknown(), &[]), None);
    }

    #[test]
    fn a_terminal_outside_every_host_is_its_holders() {
        assert_eq!(check(300, &[], vec![400]), Ok(()));
        assert_eq!(
            check(300, &[], vec![400, AGENT]),
            Err(Refusal::AgentTerminal { pid: AGENT })
        );
        assert_eq!(check(300, &[], vec![]), Err(Refusal::UnknownTerminal));
    }

    #[test]
    fn an_ssh_terminal_is_judged_by_where_its_connection_comes_from() {
        use vendetta_protocol_rt::process::SshClient;
        let local = |pid| Some(SshClient::Local(pid));
        assert_eq!(over_ssh(None, 0), Sight::Refused(Refusal::UnknownTerminal));
        assert_eq!(over_ssh(Some(SshClient::Remote), 0), Sight::Shown);
        assert_eq!(over_ssh(local(None), 0), Sight::Refused(Refusal::LocalSsh));
        // From this host, the ssh process's own standing decides.
        assert_eq!(over_ssh(local(Some(500)), 0), Sight::Ssh(500));
        assert_eq!(
            over_ssh(local(Some(500)), SSH_HOPS),
            Sight::Refused(Refusal::LocalSsh)
        );
        let judged = |ssh: Result<u64, Refusal>| {
            follow(
                7777,
                |watched| {
                    if watched.pid == 7777 {
                        Ok(900)
                    } else {
                        ssh.clone()
                    }
                },
                |watched, _| match watched.pid {
                    7777 => over_ssh(local(Some(500)), watched.hops),
                    _ => Sight::Shown,
                },
            )
        };
        let agent = Refusal::Agent {
            pid: AGENT,
            provider: "claude".into(),
        };
        assert_eq!(judged(Err(agent.clone())), Err(agent));
        assert_eq!(judged(Ok(901)), Ok(()));
    }

    #[test]
    fn rule_one_walks_past_another_workers_agents() {
        // 5: the real agent; 6: an owned test's agent under it; 7: the caller.
        let processes: Processes = [
            (5, (1, "claude".to_owned())),
            (6, (5, "claude".to_owned())),
            (7, (6, "python3".to_owned())),
            (8, (1, "zsh".to_owned())),
        ]
        .into_iter()
        .collect();
        let agent = |pid: u32, name: &str| (name == "claude" && pid != 6).then(|| name.to_owned());
        assert_eq!(
            agent_among_with(7, &processes, agent),
            Some((5, "claude".to_owned()))
        );
        assert_eq!(agent_among_with(8, &processes, agent), None);
    }

    #[test]
    fn another_state_directory_is_another_workers() {
        let state = Path::new("/home/me/.local/state/vendetta");
        assert!(elsewhere(b"XDG_STATE_HOME=/tmp/test/state\0", state));
        assert!(!elsewhere(b"XDG_STATE_HOME=/home/me/.local/state\0", state));
        assert!(!elsewhere(b"PATH=/usr/bin\0", state));
    }
}
