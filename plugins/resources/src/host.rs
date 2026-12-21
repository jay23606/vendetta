//! This host's sampler: CPU, load, memory, and network every 2 s; disks,
//! agents, processes, and a history point every 10 s. Every read is one
//! bounded file, a `statvfs`, or a macOS kernel call, in the plugin's watched loop.

use crate::{
    macos,
    sample::{self, Figures, Process, Ticks, Used},
    snapshot::{Disk, HISTORY, History, Snapshot, Usage},
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    time::Instant,
};

/// An agent this worker lists: its process, title, and project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub pid: u32,
    pub title: String,
    pub project: String,
}

/// The busiest agents and process groups the page lists.
pub const AGENTS: usize = 8;
pub const PROCESSES: usize = 5;
/// Free space two reads of one pool may differ by, written between them.
const SAME_POOL: u64 = 256 * 1024 * 1024;
/// The most processes of one agent's scope read for its memory.
const SCOPE_PROCESSES: usize = 512;

/// How far up a process's parents its agent is looked for.
const TREE_DEPTH: usize = 64;

/// Running sums for the 10 s history point being made.
#[derive(Default)]
struct Bucket {
    cpu: (f64, u32),
    memory: (f64, u32),
    rx: (f64, u32),
    tx: (f64, u32),
}

impl Bucket {
    fn add(sum: &mut (f64, u32), value: Option<f64>) {
        if let Some(value) = value {
            sum.0 += value;
            sum.1 += 1;
        }
    }

    fn mean(sum: (f64, u32)) -> Option<f64> {
        (sum.1 > 0).then(|| sum.0 / f64::from(sum.1))
    }
}

#[derive(Default)]
struct Ring {
    cpu: VecDeque<Option<f64>>,
    memory: VecDeque<Option<f64>>,
    rx: VecDeque<Option<f64>>,
    tx: VecDeque<Option<f64>>,
}

impl Ring {
    fn push(&mut self, bucket: &Bucket) {
        for (ring, sum) in [
            (&mut self.cpu, bucket.cpu),
            (&mut self.memory, bucket.memory),
            (&mut self.rx, bucket.rx),
            (&mut self.tx, bucket.tx),
        ] {
            ring.push_back(Bucket::mean(sum));
            while ring.len() > HISTORY {
                ring.pop_front();
            }
        }
    }

    fn history(&self) -> History {
        History {
            cpu: self.cpu.iter().copied().collect(),
            memory: self.memory.iter().copied().collect(),
            rx: self.rx.iter().copied().collect(),
            tx: self.tx.iter().copied().collect(),
        }
    }
}

pub struct Host {
    proc: PathBuf,
    cgroup: PathBuf,
    /// Where container runtimes keep their storage, checked for its filesystem.
    storage: Vec<PathBuf>,
    ticks: Option<(Ticks, Vec<Ticks>)>,
    network: Option<((u64, u64), Instant)>,
    bucket: Bucket,
    /// The last 10 s of CPU, for the nav entry.
    recent: VecDeque<f64>,
    ring: Ring,
    agents_before: HashMap<String, (u64, Instant)>,
    processes_before: HashMap<u32, (u64, String)>,
    processes_at: Option<Instant>,
    page_size: u64,
    clock_ticks: u64,
    pub snapshot: Snapshot,
}

impl Host {
    pub fn new(name: String) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut storage = vec![
            PathBuf::from("/var/lib/docker"),
            PathBuf::from("/var/lib/containers/storage"),
        ];
        if let Some(home) = &home {
            storage.push(home.join(".local/share/containers/storage"));
            storage.push(home.join(".local/share/docker"));
        }
        // SAFETY: sysconf reads a constant of the system's.
        let (page_size, clock_ticks) = unsafe {
            (
                libc::sysconf(libc::_SC_PAGESIZE),
                libc::sysconf(libc::_SC_CLK_TCK),
            )
        };
        Self {
            snapshot: Snapshot {
                name,
                os: std::env::consts::OS.into(),
                ..Snapshot::default()
            },
            proc: PathBuf::from("/proc"),
            cgroup: sample::cgroup_root(),
            storage,
            ticks: None,
            network: None,
            bucket: Bucket::default(),
            recent: VecDeque::new(),
            ring: Ring::default(),
            agents_before: HashMap::new(),
            processes_before: HashMap::new(),
            processes_at: None,
            page_size: page_size.max(1) as u64,
            clock_ticks: clock_ticks.max(1) as u64,
        }
    }

    fn read(&self, name: &str) -> Option<String> {
        sample::read(self.proc.join(name))
    }

    /// The counters from `/proc`.
    fn figures(&self) -> Figures {
        let (all, cores) = self
            .read("stat")
            .map(|t| sample::cpu_ticks(&t))
            .unwrap_or_default();
        Figures {
            cpu: all.map(|all| (all, cores)),
            load: self.read("loadavg").and_then(|t| sample::load(&t)),
            uptime: self.read("uptime").and_then(|t| sample::uptime(&t)),
            memory: self.read("meminfo").and_then(|t| sample::memory(&t)),
            network: self
                .read("net/dev")
                .map(|t| sample::network(&t, sample::physical_interface)),
        }
    }

    /// The 2 s sample: CPU, load, uptime, memory, network.
    pub fn sample(&mut self) {
        let figures = if cfg!(target_os = "macos") {
            macos::figures()
        } else {
            self.figures()
        };
        let snapshot = &mut self.snapshot;
        if let Some((all, cores)) = figures.cpu {
            if let Some((before, before_cores)) = &self.ticks {
                snapshot.cpu = all.busy_since(*before);
                if before_cores.len() == cores.len() {
                    snapshot.per_core = cores
                        .iter()
                        .zip(before_cores)
                        .map(|(now, then)| now.busy_since(*then).unwrap_or(0.0))
                        .collect();
                }
            }
            snapshot.cores = cores.len() as u32;
            self.ticks = Some((all, cores));
        }
        if let Some(load) = figures.load {
            snapshot.load = load;
        }
        if let Some(up) = figures.uptime {
            snapshot.uptime_s = up;
        }
        if let Some((memory, swap)) = figures.memory {
            snapshot.memory = Some(memory);
            snapshot.swap = Some(swap);
        }
        if let Some(bytes) = figures.network {
            let now = Instant::now();
            if let Some(((rx, tx), then)) = self.network {
                let seconds = now.duration_since(then).as_secs_f64().max(0.001);
                snapshot.rx = Some(bytes.0.saturating_sub(rx) as f64 / seconds);
                snapshot.tx = Some(bytes.1.saturating_sub(tx) as f64 / seconds);
            }
            self.network = Some((bytes, now));
        }
        if let Some(cpu) = snapshot.cpu {
            self.recent.push_back(cpu);
            while self.recent.len() > 5 {
                self.recent.pop_front();
            }
            snapshot.cpu_avg = Some(self.recent.iter().sum::<f64>() / self.recent.len() as f64);
        }
        Bucket::add(&mut self.bucket.cpu, snapshot.cpu);
        Bucket::add(&mut self.bucket.memory, snapshot.memory.map(Used::share));
        Bucket::add(&mut self.bucket.rx, snapshot.rx);
        Bucket::add(&mut self.bucket.tx, snapshot.tx);
    }

    /// The 10 s pass: a history point, disks, agents, processes.
    pub fn slow(&mut self, agents: Option<&[Agent]>) {
        self.ring.push(&std::mem::take(&mut self.bucket));
        self.snapshot.history = self.ring.history();
        self.snapshot.disks = self.disks();
        let first = self.processes_at.is_none();
        let processes = self.processes();
        if let Some(agents) = agents {
            self.snapshot.agents = Some(if cfg!(target_os = "macos") {
                by_tree(agents, &processes)
            } else {
                self.agents(agents)
            });
        }
        // The first pass has no time between to tell the busiest by.
        self.snapshot.processes = if first {
            Vec::new()
        } else {
            by_name(processes)
        };
    }

    /// `/`, `/home`, and the runtimes' storage, once per filesystem, each
    /// named by its mount point.
    fn disks(&self) -> Vec<Disk> {
        let mounts = self.read("self/mounts").unwrap_or_default();
        let mut disks: Vec<(u64, Disk)> = Vec::new();
        let wanted = [PathBuf::from("/"), PathBuf::from("/home")]
            .into_iter()
            .map(|path| (path, false))
            .chain(self.storage.iter().map(|path| (path.clone(), true)));
        for (path, containers) in wanted {
            if !path.exists() {
                continue;
            }
            let Some((free, total, device)) = sample::filesystem(&path) else {
                continue;
            };
            if total == 0 {
                continue;
            }
            // One filesystem: the same device, or one pool's subvolumes (btrfs
            // gives each its own device), which share its size and free space.
            if let Some((_, disk)) = disks.iter_mut().find(|(d, disk)| {
                *d == device || (disk.total == total && disk.free.abs_diff(free) < SAME_POOL)
            }) {
                disk.containers |= containers;
                continue;
            }
            disks.push((
                device,
                Disk {
                    mount: mount_point(&path, &mounts),
                    free,
                    total,
                    containers,
                },
            ));
        }
        disks.into_iter().map(|(_, disk)| disk).collect()
    }

    /// Each agent's scope's CPU and memory; an agent in no scope is left out.
    fn agents(&mut self, agents: &[Agent]) -> Vec<Usage> {
        let now = Instant::now();
        let cores = f64::from(self.snapshot.cores.max(1));
        let mut seen = HashMap::new();
        let mut rows = Vec::new();
        for agent in agents {
            let Some(cgroup) = self.read(&format!("{}/cgroup", agent.pid)) else {
                continue;
            };
            let Some(scope) = sample::cgroup_path(&cgroup).and_then(sample::agent_scope) else {
                continue;
            };
            let folder = self.cgroup.join(scope.trim_start_matches('/'));
            let Some(usec) =
                sample::read(folder.join("cpu.stat")).and_then(|t| sample::cgroup_cpu_usec(&t))
            else {
                continue;
            };
            // Resident memory of its processes, as the process table counts it:
            // `memory.current` leaves out what each charged before the move.
            let memory = self.resident(&folder);
            let cpu = self
                .agents_before
                .get(scope)
                .map(|(before, then)| {
                    let seconds = now.duration_since(*then).as_secs_f64().max(0.001);
                    usec.saturating_sub(*before) as f64 / 1e6 / seconds / cores
                })
                .unwrap_or(0.0);
            seen.insert(scope.to_owned(), (usec, now));
            rows.push(Usage {
                name: agent.title.clone(),
                project: agent.project.clone(),
                cpu: cpu.clamp(0.0, 1.0),
                memory,
            });
        }
        self.agents_before = seen;
        busiest(rows, AGENTS)
    }

    /// The resident bytes of a cgroup's processes, at most [`SCOPE_PROCESSES`] of them.
    fn resident(&self, folder: &Path) -> u64 {
        let procs = sample::read(folder.join("cgroup.procs")).unwrap_or_default();
        procs
            .lines()
            .take(SCOPE_PROCESSES)
            .filter_map(|pid| sample::read(self.proc.join(pid.trim()).join("statm")))
            .filter_map(|statm| sample::statm_resident(&statm))
            .map(|pages| pages * self.page_size)
            .sum()
    }

    /// Every process in `/proc`.
    fn listed(&self) -> Vec<Process> {
        std::fs::read_dir(&self.proc)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
                let stat = sample::process_stat(&sample::read(entry.path().join("stat"))?)?;
                Some(Process {
                    pid,
                    parent: stat.parent,
                    name: stat.name,
                    cpu_ns: (u128::from(stat.ticks) * 1_000_000_000 / u128::from(self.clock_ticks))
                        as u64,
                    memory: stat.rss_pages * self.page_size,
                })
            })
            .collect()
    }

    /// Every process, with its share of all cores since the last pass.
    fn processes(&mut self) -> Vec<(Process, f64)> {
        let now = Instant::now();
        let listed = if cfg!(target_os = "macos") {
            macos::processes()
        } else {
            self.listed()
        };
        let seconds = self
            .processes_at
            .map(|then| now.duration_since(then).as_secs_f64().max(0.001));
        self.processes_at = Some(now);
        let cores = f64::from(self.snapshot.cores.max(1));
        let before = std::mem::take(&mut self.processes_before);
        self.processes_before = listed
            .iter()
            .map(|p| (p.pid, (p.cpu_ns, p.name.clone())))
            .collect();
        shares(listed, &before, seconds, cores)
    }
}

/// Each process with its share of all cores over the `seconds` since `before`
/// was read; none on the first pass.
fn shares(
    listed: Vec<Process>,
    before: &HashMap<u32, (u64, String)>,
    seconds: Option<f64>,
    cores: f64,
) -> Vec<(Process, f64)> {
    listed
        .into_iter()
        .map(|process| {
            let spent = match before.get(&process.pid) {
                Some((then, name)) if *name == process.name => process.cpu_ns.saturating_sub(*then),
                // Another program under the PID: when it began is unknown.
                Some(_) => 0,
                // Started since the last pass, so all its time is since then.
                None => process.cpu_ns,
            };
            // A process the last pass could not read has more behind it.
            let cpu = seconds.map_or(0.0, |s| (spent as f64 / 1e9 / s / cores).min(1.0));
            (process, cpu)
        })
        .collect()
}

/// The busiest process groups by name.
fn by_name(processes: Vec<(Process, f64)>) -> Vec<Usage> {
    let mut groups: HashMap<String, Usage> = HashMap::new();
    for (process, cpu) in processes {
        // Kernel threads at rest, and on macOS other users' processes.
        if process.cpu_ns == 0 && process.memory == 0 {
            continue;
        }
        let group = groups.entry(process.name.clone()).or_insert_with(|| Usage {
            name: process.name,
            ..Usage::default()
        });
        group.cpu += cpu;
        group.memory += process.memory;
    }
    busiest(groups.into_values().collect(), PROCESSES)
}

/// Each agent's process and those under it, where there are no scopes to
/// measure by. A process under two agents is the nearer one's; an agent whose
/// process is gone is left out.
fn by_tree(agents: &[Agent], processes: &[(Process, f64)]) -> Vec<Usage> {
    let parents: HashMap<u32, u32> = processes.iter().map(|(p, _)| (p.pid, p.parent)).collect();
    let mut rows: HashMap<u32, Usage> = agents
        .iter()
        .filter(|agent| parents.contains_key(&agent.pid))
        .map(|agent| {
            let usage = Usage {
                name: agent.title.clone(),
                project: agent.project.clone(),
                ..Usage::default()
            };
            (agent.pid, usage)
        })
        .collect();
    for (process, cpu) in processes {
        let agent = std::iter::successors(Some(process.pid), |pid| parents.get(pid).copied())
            .take(TREE_DEPTH)
            .find(|pid| rows.contains_key(pid));
        if let Some(row) = agent.and_then(|pid| rows.get_mut(&pid)) {
            row.cpu = (row.cpu + cpu).min(1.0);
            row.memory += process.memory;
        }
    }
    busiest(rows.into_values().collect(), AGENTS)
}

/// The `limit` busiest by CPU, then memory, then name.
fn busiest(mut rows: Vec<Usage>, limit: usize) -> Vec<Usage> {
    rows.sort_by(|a, b| {
        b.cpu
            .total_cmp(&a.cpu)
            .then(b.memory.cmp(&a.memory))
            .then(a.name.cmp(&b.name))
    });
    rows.truncate(limit);
    rows
}

/// The mount point a path is on: the longest mount in `/proc/self/mounts`
/// that holds it.
pub fn mount_point(path: &Path, mounts: &str) -> String {
    mounts
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        // Spaces in a mount point are written \040.
        .map(|mount| mount.replace("\\040", " "))
        .filter(|mount| path.starts_with(mount))
        .max_by_key(String::len)
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_named_by_the_mount_holding_it() {
        let mounts = "/dev/nvme1n1p2 / btrfs rw 0 0\n\
            /dev/nvme1n1p2 /home btrfs rw 0 0\n\
            tmpfs /tmp tmpfs rw 0 0\n\
            /dev/sdb1 /mnt/big\\040disk ext4 rw 0 0\n";
        assert_eq!(
            mount_point(Path::new("/home/me/.local/share"), mounts),
            "/home"
        );
        assert_eq!(mount_point(Path::new("/var/lib/docker"), mounts), "/");
        assert_eq!(
            mount_point(Path::new("/mnt/big disk/x"), mounts),
            "/mnt/big disk"
        );
        assert_eq!(mount_point(Path::new("/x"), ""), "/x");
    }

    #[test]
    fn the_busiest_come_first_and_are_cut() {
        let usage = |name: &str, cpu: f64, memory: u64| Usage {
            name: name.into(),
            project: String::new(),
            cpu,
            memory,
        };
        let rows = busiest(
            vec![usage("a", 0.1, 5), usage("b", 0.3, 1), usage("c", 0.1, 9)],
            2,
        );
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["b", "c"]);
    }

    #[test]
    fn a_process_counts_its_time_since_the_last_pass() {
        let process = |pid, name: &str, seconds: f64| Process {
            pid,
            name: name.into(),
            cpu_ns: (seconds * 1e9) as u64,
            ..Process::default()
        };
        let listed = || {
            vec![
                process(1, "known", 12.0),
                process(2, "new", 4.0),
                process(3, "now-this", 50.0),
                process(4, "unread-before", 9000.0),
            ]
        };
        let before = HashMap::from([
            (1, (10_000_000_000, "known".to_owned())),
            (3, (1_000_000_000, "was-that".to_owned())),
        ]);
        let cpu = |seconds| -> Vec<f64> {
            shares(listed(), &before, seconds, 2.0)
                .into_iter()
                .map(|(_, cpu)| cpu)
                .collect()
        };
        assert_eq!(cpu(Some(10.0)), [0.1, 0.2, 0.0, 1.0]);
        assert_eq!(cpu(None), [0.0; 4]);
    }

    #[test]
    fn an_agent_holds_what_runs_under_it_but_another_agent() {
        let process = |pid, parent, cpu, memory| {
            let process = Process {
                pid,
                parent,
                memory,
                ..Process::default()
            };
            (process, cpu)
        };
        let agent = |pid, title: &str| Agent {
            pid,
            title: title.into(),
            project: "p".into(),
        };
        let rows = by_tree(
            &[agent(10, "outer"), agent(12, "inner"), agent(99, "gone")],
            &[
                process(1, 0, 0.5, 1000),
                process(10, 1, 0.1, 1),
                process(11, 10, 0.2, 2),
                process(12, 11, 0.01, 4),
                process(13, 12, 0.02, 8),
                // A loop of parents, as a reused PID can make, ends.
                process(20, 21, 0.1, 16),
                process(21, 20, 0.1, 16),
            ],
        );
        let rows: Vec<(&str, u32, u64)> = rows
            .iter()
            .map(|r| (r.name.as_str(), (r.cpu * 100.0).round() as u32, r.memory))
            .collect();
        assert_eq!(rows, [("outer", 30, 3), ("inner", 3, 12)]);
    }

    #[test]
    fn this_host_reads_its_own_figures() {
        let mut host = Host::new("here".into());
        host.sample();
        host.slow(Some(&[]));
        // Until the CPU's clock ticks on, so the next sample has time between.
        let total = || {
            let figures = if cfg!(target_os = "macos") {
                macos::figures()
            } else {
                Host::new("here".into()).figures()
            };
            figures.cpu.unwrap().0.total
        };
        let first = total();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while total() == first {
            assert!(
                std::time::Instant::now() < deadline,
                "the CPU ticks stood still"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        host.sample();
        host.slow(Some(&[]));
        let s = &host.snapshot;
        assert!(s.cores > 0);
        assert!(s.cpu.is_some());
        assert!(s.memory.is_some_and(|m| m.total > 0));
        assert!(s.disks.iter().any(|d| d.mount == "/"));
        let mounts: Vec<&str> = s.disks.iter().map(|d| d.mount.as_str()).collect();
        eprintln!("disks: {mounts:?}");
        assert!(
            !s.disks
                .windows(2)
                .any(|w| w[0].total == w[1].total && w[0].free == w[1].free),
            "one pool listed twice: {mounts:?}"
        );
        assert_eq!(s.history.cpu.len(), 2);
        assert_eq!(s.agents, Some(Vec::new()));
        assert!(!s.processes.is_empty());
    }
}
