//! An agent's work tree as it was when its latest turn began, and what changed
//! since: the "This turn" view. A snapshot is a git tree written from a
//! temporary index (the repo's index is copied, never touched), so untracked
//! files count and `.gitignore` holds; the objects go to a store of the
//! snapshot's own beside the repo's, which they read through alternates.
//! One snapshot per agent, replaced each turn, bounded in files, bytes, and
//! time, and removed with the agent.
//!
//! Nothing the repo's config names runs (filters, hooks, monitors): the calls
//! go through [`work::git_in_env`], which blanks them.

use crate::{
    git,
    work::{self, Kind, WorkFile},
};
use anyhow::{Context, Result, bail};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The longest one git call of a snapshot or comparison runs.
const STEP: Duration = Duration::from_secs(10);
/// The longest a whole snapshot or comparison runs: well under the plugin's
/// 120 s heartbeat, which a comparison made while building a page holds up.
const BUDGET: Duration = Duration::from_secs(30);
/// The longest a comparison runs, which holds up the plugin's main loop while
/// a page is built.
const COMPARE_BUDGET: Duration = Duration::from_secs(15);
/// The most files a snapshot reads in: past it the work tree is too large.
const MAX_PATHS: usize = if cfg!(test) { 500 } else { 20_000 };
/// The most bytes of changed and new files a snapshot reads in.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// A work tree held at a turn's start.
#[derive(Debug)]
pub struct Turn {
    /// The snapshot's own folder: its `objects`.
    pub dir: PathBuf,
    /// The work tree it was read from.
    pub top: PathBuf,
    /// The git tree of the work tree then.
    pub tree: String,
    /// When the agent's turn began, by the worker: which turn this is.
    pub began_ms: i64,
    /// When the snapshot was read. Long after `began_ms`, the turn's earlier
    /// edits are in it.
    pub taken_ms: i64,
    /// Files left out of it for their size.
    pub skipped: usize,
}

impl Drop for Turn {
    /// The snapshot's folder goes with its last holder: a comparison under
    /// way keeps it, and a superseded or forgotten one frees it.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Turn {
    /// The snapshot was read some time into its turn, so what the turn
    /// changed before that is not shown.
    pub fn late(&self) -> bool {
        self.taken_ms.saturating_sub(self.began_ms) > LATE_MS
    }
}

/// How far into a turn a snapshot may be read and still count as its start.
pub const LATE_MS: i64 = 5_000;

/// What the plugin holds of one agent's snapshot.
#[derive(Clone, Debug)]
pub enum Slot {
    /// Being read, for the turn begun at this time.
    Reading(i64),
    Ready(Arc<Turn>),
    /// The work tree is past the bounds, for the turn begun at this time.
    TooLarge(i64),
    /// It could not be read (not a work tree on this host, a timeout).
    Failed(i64),
}

impl Slot {
    pub fn began_ms(&self) -> i64 {
        match self {
            Self::Reading(at) | Self::TooLarge(at) | Self::Failed(at) => *at,
            Self::Ready(turn) => turn.began_ms,
        }
    }
}

/// Each agent's snapshot by its conversation key, shared with the threads
/// that read them.
#[derive(Clone, Default)]
pub struct Snapshots {
    slots: Arc<Mutex<HashMap<String, Slot>>>,
}

impl Snapshots {
    pub fn get(&self, key: &str) -> Option<Slot> {
        self.slots.lock().unwrap().get(key).cloned()
    }

    /// The turn each held snapshot is for.
    pub fn began(&self, key: &str) -> Option<i64> {
        self.get(key).map(|slot| slot.began_ms())
    }

    /// Reads `top`'s work tree for the agent `key`, whose turn began at
    /// `began_ms`, in a thread of its own, replacing its last snapshot. Each
    /// snapshot has a folder of its own, so a turn that starts before the
    /// last one is read shares nothing with it.
    pub fn begin(&self, root: &Path, key: &str, top: PathBuf, began_ms: i64) {
        let dir = root.join(folder(key));
        self.slots
            .lock()
            .unwrap()
            .insert(key.to_owned(), Slot::Reading(began_ms));
        let slots = self.slots.clone();
        let (key_owned, dir_owned) = (key.to_owned(), dir.clone());
        let spawned = std::thread::Builder::new()
            .name("turn-snapshot".into())
            .spawn(move || {
                let (key, dir) = (key_owned, dir_owned);
                let slot = match snapshot(&top, &dir) {
                    // Read when it was done: edits made while it ran are in it.
                    Ok(Taken::Tree { tree, skipped }) => Slot::Ready(Arc::new(Turn {
                        dir,
                        top,
                        tree,
                        began_ms,
                        taken_ms: now_ms(),
                        skipped,
                    })),
                    Ok(Taken::TooLarge) => {
                        let _ = std::fs::remove_dir_all(&dir);
                        Slot::TooLarge(began_ms)
                    }
                    Err(error) => {
                        let _ = std::fs::remove_dir_all(&dir);
                        eprintln!("vendetta-diff: turn snapshot of {key}: {error:#}");
                        Slot::Failed(began_ms)
                    }
                };
                // A later turn already replaced this one, or the agent went:
                // the unused slot drops here, and a `Turn` removes its folder.
                let mut slots = slots.lock().unwrap();
                if slots
                    .get(&key)
                    .is_some_and(|now| matches!(now, Slot::Reading(at) if *at == began_ms))
                {
                    slots.insert(key, slot);
                }
            });
        if spawned.is_err() {
            let mut slots = self.slots.lock().unwrap();
            if matches!(slots.get(key), Some(Slot::Reading(at)) if *at == began_ms) {
                slots.insert(key.to_owned(), Slot::Failed(began_ms));
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Drops one agent's snapshot: its work tree is not on this host.
    pub fn forget(&self, key: &str) {
        self.slots.lock().unwrap().remove(key);
    }

    /// Drops the snapshots of agents no longer in `live`; each folder goes
    /// with the last holder of its snapshot.
    pub fn retain(&self, live: impl Fn(&str) -> bool) {
        self.slots.lock().unwrap().retain(|key, _| live(key));
    }
}

/// A new snapshot folder, named from the agent's key and unique in this run.
fn folder(key: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "turn-{}-{}",
        crate::views::h12(key),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Removes every snapshot folder under `root`: a plugin that restarted
/// holds none, so none may stay.
pub fn clear(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with("turn-") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// What reading a work tree gave.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    Tree {
        tree: String,
        skipped: usize,
    },
    /// Past the bounds: too many files or bytes to read in.
    TooLarge,
}

struct Clock(Instant, Duration);

impl Clock {
    fn new(budget: Duration) -> Self {
        Self(Instant::now(), budget)
    }

    /// The time a next call may take: a step, or what the budget has left.
    fn step(&self) -> Result<Duration> {
        let left = self.1.saturating_sub(self.0.elapsed());
        if left.is_zero() {
            bail!("Reading the work tree took too long");
        }
        Ok(STEP.min(left))
    }
}

/// Reads `top`'s work tree into the snapshot folder `dir`.
pub fn snapshot(top: &Path, dir: &Path) -> Result<Taken> {
    let store = dir.join("objects");
    let clock = Clock::new(BUDGET);
    let common = common_objects(top, &clock)?;
    write_tree(top, &store, &[common], &dir.join("index"), &clock)
}

/// The repo's own object store.
fn common_objects(top: &Path, clock: &Clock) -> Result<PathBuf> {
    let (ok, out) = git::run_env(
        Some(top),
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        None,
        &[],
        clock.step()?,
    )?;
    if !ok {
        bail!("{} is not a work tree", top.display());
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()).join("objects"))
}

fn alternates(stores: &[PathBuf]) -> OsString {
    let mut joined = OsString::new();
    for (n, store) in stores.iter().enumerate() {
        if n > 0 {
            joined.push(":");
        }
        joined.push(store);
    }
    joined
}

/// Writes the tree of `top`'s work tree: the repo's index copied to `index`,
/// every change and new file not ignored added to the copy, new objects into
/// `store`, the objects it needs read from `stores` as well.
fn write_tree(
    top: &Path,
    store: &Path,
    stores: &[PathBuf],
    index: &Path,
    clock: &Clock,
) -> Result<Taken> {
    std::fs::create_dir_all(store).context("Making a snapshot folder")?;
    if let Some(parent) = index.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (store_env, alternates_env, index_env) = (
        store.as_os_str().to_owned(),
        alternates(stores),
        index.as_os_str().to_owned(),
    );
    let env: [(&str, &std::ffi::OsStr); 3] = [
        ("GIT_INDEX_FILE", &index_env),
        ("GIT_OBJECT_DIRECTORY", &store_env),
        ("GIT_ALTERNATE_OBJECT_DIRECTORIES", &alternates_env),
    ];
    let git = |args: &[&str], input: Option<&[u8]>| -> Result<(bool, Vec<u8>)> {
        work::git_in_env(top, args, input, &env, Some(clock.step()?))
    };
    // The repo's index, so staged work, tracked files that are ignored, and
    // file stats are as the repo has them; a split or unreadable index falls
    // back to HEAD's tree.
    let (_, real) = git::run_env(
        Some(top),
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        None,
        &[],
        clock.step()?,
    )?;
    let real = PathBuf::from(String::from_utf8_lossy(&real).trim());
    let listing = [
        "ls-files",
        "-z",
        "--modified",
        "--others",
        "--exclude-standard",
    ];
    let listed = match std::fs::copy(&real, index) {
        Ok(_) => git(&listing, None),
        Err(error) => Err(error.into()),
    };
    let listed = match listed {
        Ok((true, listed)) => listed,
        _ => {
            let _ = std::fs::remove_file(index);
            let (head, _) = git::run_env(
                Some(top),
                &["rev-parse", "--verify", "--quiet", "HEAD"],
                None,
                &[],
                clock.step()?,
            )?;
            if head && !git(&["read-tree", "HEAD"], None)?.0 {
                bail!("git read-tree failed");
            }
            let (ok, listed) = git(&listing, None)?;
            if !ok {
                bail!("git ls-files failed");
            }
            listed
        }
    };
    // What `add` would read: files changed since the index, and new ones.
    let candidates = work::paths(&listed);
    if candidates.len() > MAX_PATHS {
        return Ok(Taken::TooLarge);
    }
    let mut bytes = 0u64;
    let mut left_out = Vec::new();
    for path in &candidates {
        let Ok(meta) = std::fs::symlink_metadata(top.join(path)) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if meta.len() > work::MAX_FILE {
            left_out.push(path.clone());
            continue;
        }
        bytes += meta.len();
        if bytes > MAX_BYTES {
            return Ok(Taken::TooLarge);
        }
    }
    if left_out.is_empty() {
        git(&["add", "--all", "--ignore-errors"], None)?;
    } else {
        // Each file past the size bound stays out, as it was in the index.
        let mut spec = b".\0".to_vec();
        for path in &left_out {
            spec.extend_from_slice(b":(exclude,literal)");
            spec.extend_from_slice(path.as_bytes());
            spec.push(0);
        }
        git(
            &[
                "add",
                "--all",
                "--ignore-errors",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ],
            Some(&spec),
        )?;
    }
    let (ok, tree) = git(&["write-tree"], None)?;
    if !ok {
        bail!("git write-tree failed");
    }
    Ok(Taken::Tree {
        tree: String::from_utf8_lossy(&tree).trim().to_owned(),
        skipped: left_out.len(),
    })
}

/// What changed in a work tree since a turn began.
#[derive(Debug)]
pub struct Changes {
    pub files: Vec<WorkFile>,
    /// Files changed beyond those read.
    pub more: usize,
    /// Files left out for their size, in the snapshot or now.
    pub skipped: usize,
}

/// The work tree now against `turn`'s snapshot of it. `scratch_root` holds
/// the comparison's objects, removed after.
pub fn compare(turn: &Turn, scratch_root: &Path) -> Result<Changes> {
    let clock = Clock::new(COMPARE_BUDGET);
    let scratch = work::tempdir(scratch_root)?;
    let now_store = scratch.0.join("objects");
    let stores = [turn.dir.join("objects"), common_objects(&turn.top, &clock)?];
    let now = match write_tree(
        &turn.top,
        &now_store,
        &stores,
        &scratch.0.join("index"),
        &clock,
    )? {
        Taken::Tree { tree, skipped } => (tree, skipped),
        Taken::TooLarge => bail!("The work tree is too large to compare"),
    };
    // Both trees' objects are readable through the comparison's store.
    let all = [stores[0].clone(), stores[1].clone()];
    let (store_env, alternates_env) = (now_store.as_os_str().to_owned(), alternates(&all));
    let env: [(&str, &std::ffi::OsStr); 2] = [
        ("GIT_OBJECT_DIRECTORY", &store_env),
        ("GIT_ALTERNATE_OBJECT_DIRECTORIES", &alternates_env),
    ];
    if now.0 == turn.tree {
        return Ok(Changes {
            files: Vec::new(),
            more: 0,
            skipped: turn.skipped.max(now.1),
        });
    }
    let (ok, out) = work::git_in_env(
        &turn.top,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-status",
            &turn.tree,
            &now.0,
        ],
        None,
        &env,
        Some(clock.step()?),
    )?;
    if !ok {
        bail!("git diff-tree failed");
    }
    let named = work::named(&out);
    let more = named.len().saturating_sub(work::MAX_FILES);
    let named: Vec<(char, String)> = named.into_iter().take(work::MAX_FILES).collect();
    let paths: Vec<String> = named.iter().map(|(_, path)| path.clone()).collect();
    let before = work::blobs(&turn.top, &turn.tree, &paths, &env, clock.step()?)?;
    let after = work::blobs(&turn.top, &now.0, &paths, &env, clock.step()?)?;
    let mut total = 0u64;
    let mut files = Vec::new();
    let by_path: BTreeMap<&String, char> = named.iter().map(|(l, p)| (p, *l)).collect();
    for (path, letter) in by_path {
        let old = before.get(path).cloned().unwrap_or_default();
        let new = match after.get(path) {
            Some(bytes) => Some(bytes.clone()),
            None if letter == 'D' => Some(Vec::new()),
            None => continue,
        };
        // A blob past the size bound is listed, not diffed.
        let new = new.filter(|bytes| bytes.len() as u64 <= work::MAX_FILE);
        if let Some(file) = work::render(
            work::RenderFile {
                path,
                kind: Kind::Unstaged,
                letter,
                old,
                new,
            },
            &mut total,
            &scratch.0,
            clock.step()?,
        )? {
            files.push(file);
        }
    }
    Ok(Changes {
        files,
        more,
        skipped: turn.skipped.max(now.1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join(".gitignore"), "target/\n*.log\n").unwrap();
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(repo.join("keep.txt"), "kept\n").unwrap();
        std::fs::create_dir(repo.join("target")).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "start"]);
        (temp, repo)
    }

    fn turn_of(temp: &Path, repo: &Path) -> Turn {
        let dir = temp.join("turn-a");
        let Taken::Tree { tree, skipped } = snapshot(repo, &dir).unwrap() else {
            panic!("too large");
        };
        Turn {
            dir,
            top: repo.to_path_buf(),
            tree,
            began_ms: 1,
            taken_ms: 2,
            skipped,
        }
    }

    fn state(repo: &Path) -> (Vec<u8>, std::time::SystemTime) {
        let index = repo.join(".git/index");
        (
            std::fs::read(&index).unwrap(),
            std::fs::metadata(&index).unwrap().modified().unwrap(),
        )
    }

    #[test]
    fn a_turn_shows_what_changed_since_it_began_and_not_what_was_there() {
        let (temp, repo) = fixture();
        // Before the turn: an uncommitted edit, an untracked file, an ignored one.
        std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(repo.join("early.txt"), "early\n").unwrap();
        std::fs::write(repo.join("debug.log"), "noise\n").unwrap();
        std::fs::write(repo.join("target/out"), "built\n").unwrap();
        let before = state(&repo);
        let turn = turn_of(temp.path(), &repo);
        // The snapshot touched neither the index nor the working copy.
        assert_eq!(state(&repo), before);
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap(),
            "one\ntwo\nthree\n"
        );
        // Nothing yet changed this turn.
        let none = compare(&turn, temp.path()).unwrap();
        assert!(none.files.is_empty(), "{:?}", none.files);
        // The turn: edits a file again, makes a new one, removes one, writes
        // ignored files, and edits the early untracked file.
        std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        std::fs::write(repo.join("made.txt"), "made\n").unwrap();
        std::fs::remove_file(repo.join("keep.txt")).unwrap();
        std::fs::write(repo.join("debug.log"), "more noise\n").unwrap();
        std::fs::write(repo.join("target/out"), "rebuilt\n").unwrap();
        std::fs::write(repo.join("early.txt"), "early\nlate\n").unwrap();
        let changes = compare(&turn, temp.path()).unwrap();
        let by: HashMap<&str, &WorkFile> =
            changes.files.iter().map(|f| (f.path.as_str(), f)).collect();
        let mut names: Vec<&str> = by.keys().copied().collect();
        names.sort();
        assert_eq!(names, ["a.txt", "early.txt", "keep.txt", "made.txt"]);
        // Only this turn's lines: not the edit made before it.
        assert_eq!((by["a.txt"].add, by["a.txt"].del), (1, 0));
        assert_eq!((by["early.txt"].add, by["early.txt"].del), (1, 0));
        assert_eq!(by["made.txt"].letter, 'A');
        assert_eq!(by["keep.txt"].letter, 'D');
        // Still the same repo state afterward.
        assert_eq!(state(&repo).0, before.0);
        assert!(
            !changes
                .files
                .iter()
                .any(|f| f.path.contains("debug") || f.path.contains("target"))
        );
    }

    #[test]
    fn a_file_past_the_size_bound_is_left_out_and_counted() {
        let (temp, repo) = fixture();
        let big = vec![b'x'; work::MAX_FILE as usize + 1];
        std::fs::write(repo.join("big.dat"), &big).unwrap();
        let turn = turn_of(temp.path(), &repo);
        assert_eq!(turn.skipped, 1);
        // It changing is not seen; a small file's change is.
        std::fs::write(repo.join("big.dat"), vec![b'y'; big.len()]).unwrap();
        std::fs::write(repo.join("small.txt"), "s\n").unwrap();
        let changes = compare(&turn, temp.path()).unwrap();
        let names: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["small.txt"]);
        assert_eq!(changes.skipped, 1);
    }

    #[test]
    fn a_work_tree_with_too_many_files_is_too_large_and_leaves_nothing() {
        let (temp, repo) = fixture();
        let many = repo.join("many");
        std::fs::create_dir(&many).unwrap();
        for n in 0..=MAX_PATHS {
            std::fs::write(many.join(format!("{n}")), "").unwrap();
        }
        let dir = temp.path().join("turn-big");
        assert_eq!(snapshot(&repo, &dir).unwrap(), Taken::TooLarge);
    }

    #[test]
    fn a_comparison_that_git_refuses_is_an_error_not_an_empty_view() {
        let (temp, repo) = fixture();
        let mut turn = turn_of(temp.path(), &repo);
        turn.tree = "0123456789012345678901234567890123456789".into();
        std::fs::write(repo.join("x.txt"), "x\n").unwrap();
        assert!(compare(&turn, temp.path()).is_err());
    }

    #[test]
    fn two_snapshots_of_one_agent_use_two_folders() {
        let root = Path::new("/r");
        assert_ne!(root.join(folder("key")), root.join(folder("key")));
    }

    #[test]
    fn staged_work_and_a_repo_with_no_commit_snapshot_too() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("fresh");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("s.txt"), "staged\n").unwrap();
        git(&repo, &["add", "s.txt"]);
        std::fs::write(repo.join("u.txt"), "untracked\n").unwrap();
        let turn = turn_of(temp.path(), &repo);
        std::fs::write(repo.join("u.txt"), "untracked\nmore\n").unwrap();
        let changes = compare(&turn, temp.path()).unwrap();
        let names: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, ["u.txt"]);
    }

    #[test]
    fn the_slots_replace_each_turn_and_go_with_the_agent() {
        let (temp, repo) = fixture();
        let root = temp.path().join("state");
        std::fs::create_dir(&root).unwrap();
        let slots = Snapshots::default();
        slots.begin(&root, "key", repo.clone(), 10);
        let wait = |slots: &Snapshots, at: i64| {
            for _ in 0..400 {
                if matches!(slots.get("key"), Some(Slot::Ready(turn)) if turn.began_ms == at) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("no snapshot for {at}");
        };
        wait(&slots, 10);
        std::fs::write(repo.join("new.txt"), "n\n").unwrap();
        slots.begin(&root, "key", repo, 20);
        wait(&slots, 20);
        let Some(Slot::Ready(turn)) = slots.get("key") else {
            panic!("no snapshot");
        };
        assert!(turn.dir.exists());
        // Each turn has a folder of its own.
        slots.retain(|_| false);
        assert!(slots.get("key").is_none());
        // The snapshot goes with its last holder: one being compared stays whole.
        assert!(turn.dir.exists());
        let dir = turn.dir.clone();
        drop(turn);
        assert!(!dir.exists());
        clear(&root);
    }
}
