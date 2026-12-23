//! The clone's scripts, run on folders here as a sandbox runs them, and what
//! is read from their answers.

use super::*;
use crate::people::sandboxes::ssh_hosts::TAKE;
use std::{io::Write, path::PathBuf, process::Output};

/// Runs `script` as the sandbox does, `stdin` piped in.
fn sh(script: &str, args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new("/bin/sh")
        .args(["-c", script, "sh"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A script that needs no bundle may end before it is all written.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

/// Runs `script` as [`send`] does: told `length` bytes, given `input`.
fn sent(script: &str, args: &[&str], length: usize, input: &[u8]) -> Output {
    let length = length.to_string();
    let mut all = vec![length.as_str()];
    all.extend(args);
    sh(&format!("{TAKE}{script}"), &all, input)
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = owner_git(repo)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(["-c", "protocol.file.allow=always"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A repository with a few files, its bundle, and an empty clone's folder.
struct World {
    _root: tempfile::TempDir,
    repo: PathBuf,
    clone: PathBuf,
    bundle: Vec<u8>,
}

impl World {
    fn new() -> Self {
        Self::with(&[])
    }

    /// With `more` files, each holding its name.
    fn with(more: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let (repo, clone) = (root.path().join("repo"), root.path().join("clone"));
        for folder in [&repo, &clone] {
            std::fs::create_dir(folder).unwrap();
        }
        git(&repo, &["init", "--quiet", "--initial-branch=main"]);
        for (file, text) in [("a.txt", "a\n"), (".hidden", "h\n"), ("src/b.txt", "b\n")] {
            let path = repo.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        for file in more {
            let path = repo.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{file}\n")).unwrap();
        }
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "--quiet", "-m", "one"]);
        let file = root.path().join("bundle");
        let path = file.display().to_string();
        git(
            &repo,
            &["bundle", "create", "--quiet", &path, "HEAD", "--branches"],
        );
        let bundle = std::fs::read(file).unwrap();
        Self {
            _root: root,
            repo,
            clone,
            bundle,
        }
    }

    /// A make whose bundle ends after `bytes`.
    fn make_cut(&self, bytes: usize) -> Output {
        let clone = self.clone.display().to_string();
        let args = [clone.as_str(), "https://example.com/r.git"];
        sent(MAKE, &args, self.bundle.len(), &self.bundle[..bytes])
    }

    fn make(&self) {
        let output = self.make_cut(self.bundle.len());
        assert!(output.status.success(), "{output:?}");
    }

    /// What [`READ`] says of it, told `what`: nothing, `running` or `stopped`.
    fn answer(&self, what: &str) -> Result<String> {
        let clone = self.clone.display().to_string();
        let output = sh(&format!("{INSIDE}{READ}"), &[&clone, what], b"");
        ensure!(output.status.success(), "{output:?}");
        Ok(String::from_utf8(output.stdout)?)
    }

    fn read(&self, all: bool) -> Result<Option<Holds>> {
        holds(&self.answer(if all { "running" } else { "" })?)
    }

    fn loose(&self, what: &str) -> Loose {
        holds(&self.answer(what).unwrap()).unwrap().unwrap().loose
    }

    /// Its folder, as git names it.
    fn folder(&self) -> String {
        std::fs::canonicalize(&self.clone)
            .unwrap()
            .display()
            .to_string()
    }

    fn looks_made(&self) -> bool {
        let clone = self.clone.display().to_string();
        let output = sh(LOOK, &[&clone], b"");
        assert!(output.status.success(), "{output:?}");
        output.stdout == b"made\n"
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.clone)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn text(&self, file: &str) -> String {
        std::fs::read_to_string(self.clone.join(file)).unwrap()
    }

    /// Whole, clean, its origin set, and nothing of the making left.
    fn assert_finished(&self) {
        assert_eq!(self.names(), [".git", ".hidden", "a.txt", "src"]);
        assert_eq!(git(&self.clone, &["status", "--porcelain"]), "");
        assert_eq!(
            git(&self.clone, &["rev-parse", "HEAD"]),
            git(&self.repo, &["rev-parse", "HEAD"])
        );
        assert_eq!(
            git(&self.clone, &["remote", "get-url", "origin"]),
            "https://example.com/r.git"
        );
        assert!(self.looks_made());
    }

    /// A finished clone taken back to where a make was cut off: whole aside,
    /// with `moved` of its files in their place already.
    fn cut_while_moving(&self, moved: &[&str]) {
        self.make();
        let whole = self.clone.join(".vendetta-clone.whole");
        std::fs::create_dir(&whole).unwrap();
        for name in [".git", ".hidden", "a.txt", "src"] {
            if !moved.contains(&name) {
                std::fs::rename(self.clone.join(name), whole.join(name)).unwrap();
            }
        }
    }
}

#[test]
fn a_clone_is_made_whole_once() {
    let world = World::new();
    assert!(!world.looks_made());
    world.make();
    world.assert_finished();
    world.make();
    world.assert_finished();
}

/// `mv` and `[` read such names as options.
#[test]
fn a_clone_of_files_named_like_options_is_made() {
    let world = World::with(&["-foo", "-e", "!", "-rf/x", "a b", "--"]);
    world.make();
    assert_eq!(git(&world.clone, &["status", "--porcelain"]), "");
    for name in ["-foo", "-e", "!", "-rf/x", "a b", "--"] {
        assert_eq!(world.text(name), format!("{name}\n"));
    }
    assert!(world.looks_made());
}

/// The clone's work outlives a make run over it, whoever asked for one.
#[test]
fn a_live_clone_is_never_made_again() {
    let world = World::new();
    world.make();
    git(&world.clone, &["checkout", "--quiet", "-b", "work"]);
    std::fs::write(world.clone.join("new.txt"), "new\n").unwrap();
    git(&world.clone, &["add", "new.txt"]);
    git(&world.clone, &["commit", "--quiet", "-m", "work"]);
    let head = git(&world.clone, &["rev-parse", "HEAD"]);
    std::fs::write(world.clone.join("a.txt"), "changed\n").unwrap();
    std::fs::remove_file(world.clone.join("src/b.txt")).unwrap();
    std::fs::write(world.clone.join("untracked.txt"), "u\n").unwrap();
    // What an earlier make left behind goes, the clone stays.
    std::fs::create_dir_all(world.clone.join(".vendetta-clone.whole/src")).unwrap();
    assert!(!world.looks_made());
    world.make();
    assert_eq!(git(&world.clone, &["rev-parse", "HEAD"]), head);
    assert_eq!(world.text("a.txt"), "changed\n");
    assert_eq!(world.text("untracked.txt"), "u\n");
    assert!(!world.clone.join("src/b.txt").exists());
    assert!(!world.clone.join(".git/.git").exists());
    assert!(world.looks_made());
}

#[test]
fn a_make_cut_off_is_finished_by_the_next() {
    // While cloning: the half is thrown away.
    let world = World::new();
    let half = world.clone.join(".vendetta-clone");
    std::fs::create_dir_all(half.join(".git/objects")).unwrap();
    std::fs::write(half.join("a.txt"), "half").unwrap();
    assert_eq!(world.read(true).unwrap(), None);
    world.make();
    world.assert_finished();
    // The bundle's stream itself cut.
    let world = World::new();
    for bytes in [0, world.bundle.len() / 2, world.bundle.len() - 1] {
        assert_cut_short(&world.make_cut(bytes));
        assert!(world.names().is_empty(), "{:?}", world.names());
    }
    world.make();
    world.assert_finished();
    // While moving, at each step: it goes on.
    for moved in [
        &[][..],
        &["a.txt"],
        &[".hidden", "a.txt"],
        &[".hidden", "a.txt", "src"],
        &[".git", ".hidden", "a.txt", "src"],
    ] {
        let world = World::new();
        world.cut_while_moving(moved);
        assert!(!world.looks_made(), "{moved:?}");
        if !moved.contains(&".git") {
            assert_eq!(world.read(true).unwrap(), None, "{moved:?}");
        }
        world.make();
        world.assert_finished();
    }
}

fn assert_cut_short(output: &Output) {
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() && said.contains("cut short"),
        "{output:?}"
    );
}

/// A command inside reads a lost connection as its input's end: the script
/// never sees what came of it.
#[test]
fn what_is_sent_is_used_whole_or_not_at_all() {
    let input = b"0123456789";
    let whole = sent(r#"cat "$f"; echo "$1""#, &["arg"], input.len(), input);
    assert!(whole.status.success(), "{whole:?}");
    assert_eq!(whole.stdout, b"0123456789arg\n");
    for bytes in 0..input.len() {
        let cut = sent(r#"cat "$f""#, &[], input.len(), &input[..bytes]);
        assert_cut_short(&cut);
        assert!(cut.stdout.is_empty(), "{cut:?}");
    }
}

#[test]
fn a_fetch_cut_short_changes_nothing() {
    let world = World::new();
    world.make();
    git(
        &world.repo,
        &["commit", "--quiet", "--allow-empty", "-m", "two"],
    );
    let file = world.repo.join("../update").display().to_string();
    git(
        &world.repo,
        &["bundle", "create", "--quiet", &file, "refs/heads/main"],
    );
    let bundle = std::fs::read(&file).unwrap();
    let clone = world.clone.display().to_string();
    let args = [clone.as_str(), "+refs/heads/main:refs/remotes/owner/main"];
    let owners = || git(&world.clone, &["for-each-ref", "refs/remotes/owner/"]);
    assert_cut_short(&sent(FETCH, &args, bundle.len(), &bundle[..60]));
    assert_eq!(owners(), "");
    let output = sent(FETCH, &args, bundle.len(), &bundle);
    assert!(output.status.success(), "{output:?}");
    assert!(
        owners().ends_with("refs/remotes/owner/main"),
        "{}",
        owners()
    );
}

/// A run may go on inside with its connection gone.
#[test]
fn a_make_waits_for_one_still_going_and_leaves_what_it_made() {
    let world = World::new();
    // One that waits for the rest of its input, for good, holds nobody up.
    let clone = world.clone.display().to_string();
    let mut hung = Command::new("/bin/sh")
        .args(["-c", &format!("{TAKE}{MAKE}"), "sh", "1000", &clone, "x"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    // Another is past that, the lock its own.
    let lock = File::open(&world.clone).unwrap();
    lock.lock().unwrap();
    std::thread::scope(|scope| {
        let second = scope.spawn(|| world.make());
        // The first ends its work before the second may start: agents work in it already.
        let made = World::new();
        made.make();
        std::fs::write(made.clone.join("a.txt"), "changed\n").unwrap();
        assert!(!world.clone.join(".vendetta-clone").exists());
        for name in made.names() {
            std::fs::rename(made.clone.join(&name), world.clone.join(&name)).unwrap();
        }
        lock.unlock().unwrap();
        second.join().unwrap();
    });
    assert_eq!(world.text("a.txt"), "changed\n");
    assert_eq!(git(&world.clone, &["status", "--porcelain"]), "M a.txt");
    drop(hung.stdin.take());
    assert!(!hung.wait().unwrap().success());
    assert_eq!(world.names(), [".git", ".hidden", "a.txt", "src"]);
}

#[test]
fn files_in_the_way_of_a_clone_stay() {
    let world = World::new();
    std::fs::create_dir(world.clone.join("src")).unwrap();
    std::fs::write(world.clone.join("src/mine.txt"), "mine\n").unwrap();
    std::fs::write(world.clone.join("a.txt"), "mine\n").unwrap();
    world.make();
    assert_eq!(world.text("a.txt"), "mine\n");
    assert_eq!(world.text("src/mine.txt"), "mine\n");
    // What the clone has beside them is there too.
    assert_eq!(world.text("src/b.txt"), "b\n");
    assert_eq!(
        git(&world.clone, &["status", "--porcelain"]),
        "M a.txt\n?? src/mine.txt"
    );
}

#[test]
fn makes_at_once_make_one_clone() {
    let world = World::new();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| world.make());
        }
    });
    world.assert_finished();
}

#[test]
fn only_an_empty_folder_reads_as_no_clone() {
    let world = World::new();
    assert_eq!(world.read(true).unwrap(), None);
    // A VM's volume has its own.
    std::fs::create_dir(world.clone.join("lost+found")).unwrap();
    assert_eq!(world.read(false).unwrap(), None);
    // Files whose .git is gone are somebody's.
    std::fs::write(world.clone.join("notes"), "").unwrap();
    let error = world.read(false).unwrap_err().to_string();
    assert!(error.contains("no clone's"), "{error}");
    // So is a clone git cannot read, and a folder that cannot be entered.
    std::fs::create_dir(world.clone.join(".git")).unwrap();
    world.read(false).unwrap_err();
    let gone = sh(READ, &["/nonexistent/clone", ""], b"");
    assert!(!gone.status.success() && gone.stdout.is_empty(), "{gone:?}");
}

/// A make cut off while moving left the clone's own files there; others are
/// somebody's, as without it.
#[test]
fn files_beside_a_half_moved_clone_are_not_nothing() {
    for (file, whose) in [
        ("notes", true),
        ("a.txt", true),
        (".vendetta-clone/x", false),
    ] {
        let world = World::new();
        world.cut_while_moving(&[".hidden"]);
        std::fs::create_dir(world.clone.join("lost+found")).unwrap();
        assert_eq!(world.read(true).unwrap(), None);
        let path = world.clone.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "mine\n").unwrap();
        if whose {
            let error = world.read(true).unwrap_err().to_string();
            assert!(error.contains("no clone's"), "{file}: {error}");
        } else {
            assert_eq!(world.read(true).unwrap(), None, "{file}");
        }
    }
}

#[test]
fn a_clones_branches_and_changes_are_read() {
    let world = World::new();
    world.make();
    git(&world.clone, &["branch", "work/two"]);
    let sha = git(&world.repo, &["rev-parse", "HEAD"]);
    let heads = format!("{sha}\trefs/heads/main\n{sha}\trefs/heads/work/two\n");
    let read = |all| world.read(all).unwrap().unwrap();
    let changed = |count| Loose {
        changes: [(world.folder(), count)].into(),
        ..Loose::default()
    };
    assert_eq!(read(false).loose, Loose::default());
    assert_eq!(read(false).heads, heads);
    assert_eq!(read(true).loose, changed(0));
    std::fs::write(world.clone.join("a.txt"), "changed\n").unwrap();
    std::fs::write(world.clone.join("changes 7"), "").unwrap();
    assert_eq!(read(true).heads, heads);
    assert_eq!(read(true).loose, changed(2));
}

/// An empty commit in `folder`.
fn commit(folder: &Path, text: &str) -> String {
    git(folder, &["commit", "--quiet", "--allow-empty", "-m", text]);
    git(folder, &["rev-parse", "HEAD"])
}

/// What `fetch` cannot bring, as it is on no branch.
#[test]
fn work_on_no_branch_is_read() {
    let world = World::new();
    world.make();
    // A HEAD on a commit some branch has is nothing more.
    git(&world.clone, &["checkout", "--quiet", "--detach"]);
    assert!(world.loose("running").commits.is_empty());
    let one = commit(&world.clone, "one");
    let two = commit(&world.clone, "two");
    assert_eq!(world.loose("running").commits, [two.clone(), one.clone()]);
    assert_eq!(world.loose("running").stashes, 0);
    for text in ["one\n", "two\n"] {
        std::fs::write(world.clone.join("a.txt"), text).unwrap();
        git(&world.clone, &["stash", "--quiet"]);
    }
    assert_eq!(world.loose("running").stashes, 2);
    git(&world.clone, &["checkout", "--quiet", "main"]);
    assert!(world.loose("running").commits.is_empty());
    // Whatever else has them; one a remote has is there.
    for (name, count) in [
        ("refs/tags/backup", 2),
        ("refs/notes/mine", 2),
        ("refs/remotes/origin/x", 0),
        ("refs/prefetch/remotes/origin/x", 0),
    ] {
        git(&world.clone, &["update-ref", name, &two]);
        assert_eq!(world.loose("running").commits.len(), count, "{name}");
        git(&world.clone, &["update-ref", "-d", name]);
    }

    // Worktrees: one in the clone, no change of the clone's own, one outside.
    let (inside, outside) = (world.clone.join("trees/a b"), world.repo.join("../outside"));
    for folder in [&inside, &outside] {
        let folder = folder.display().to_string();
        git(
            &world.clone,
            &["worktree", "add", "--quiet", "--detach", &folder],
        );
    }
    let outside = std::fs::canonicalize(outside).unwrap();
    let head = commit(&outside, "three");
    std::fs::write(outside.join("new.txt"), "").unwrap();
    std::fs::write(inside.join("new.txt"), "").unwrap();
    std::fs::write(inside.join("b.txt"), "").unwrap();
    let inside = format!("{}/trees/a b", world.folder());
    let outside = outside.display().to_string();
    let running = world.loose("running");
    assert_eq!(running.commits, [head]);
    assert_eq!(
        running.changes,
        [
            (world.folder(), 0),
            (inside.clone(), 2),
            (outside.clone(), 1)
        ]
        .into()
    );
    assert!(running.unseen.is_empty());

    // Where only the clone is, the one outside is said to be there; its commits are the clone's.
    std::fs::rename(&outside, world.repo.join("../away")).unwrap();
    let stopped = world.loose("stopped");
    assert_eq!(stopped.commits, running.commits);
    assert_eq!(stopped.changes, [(world.folder(), 0), (inside, 2)].into());
    assert_eq!(stopped.unseen, std::slice::from_ref(&outside));
    // In the sandbox itself it is gone, with nothing in it.
    let running = world.loose("running");
    assert_eq!(running.changes[&outside], 0);
    assert!(running.unseen.is_empty());
    // One git cannot read is not one with no changes.
    std::fs::create_dir(&outside).unwrap();
    world.answer("running").unwrap_err();
}

/// The owner's repository would name a commit that nothing has.
#[test]
fn work_in_a_submodule_is_read() {
    let world = World::new();
    let library = world.repo.join("../library");
    std::fs::create_dir(&library).unwrap();
    git(&library, &["init", "--quiet", "--initial-branch=main"]);
    commit(&library, "library");
    // A release on no branch of its remote's, and a commit nothing there names.
    git(&library, &["checkout", "--quiet", "--detach"]);
    commit(&library, "release");
    git(&library, &["tag", "v1"]);
    let pinned = commit(&library, "pinned");
    git(&library, &["checkout", "--quiet", "main"]);
    git(
        &library,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    let from = format!(
        "file://{}",
        std::fs::canonicalize(&library).unwrap().display()
    );
    world.make();
    git(
        &world.clone,
        &["submodule", "--quiet", "add", &from, "vendor/lib"],
    );
    git(&world.clone, &["commit", "--quiet", "-m", "library"]);
    let inside = world.clone.join("vendor/lib");
    let of = |loose: Loose| (loose.unpushed, loose.stashes, loose.changes.values().sum());
    let read = || of(world.loose("running"));
    for at in ["main", "v1", &pinned] {
        git(&inside, &["fetch", "--quiet", "origin", at]);
        git(&inside, &["checkout", "--quiet", "--detach", at]);
        // The new pointer is the one change.
        assert_eq!(read(), (0, 0, usize::from(at != "main")), "{at}");
    }
    commit(&inside, "mine");
    git(&world.clone, &["commit", "--quiet", "-am", "pointer"]);
    assert_eq!(read(), (1, 0, 0));
    std::fs::write(inside.join("new"), "").unwrap();
    assert_eq!(read(), (1, 0, 1));
    git(&inside, &["stash", "--quiet", "--include-untracked"]);
    assert_eq!(read(), (1, 1, 0));
    // One no longer checked out keeps its own.
    git(&inside, &["branch", "mine"]);
    let without = ["submodule", "--quiet", "deinit", "vendor/lib"];
    git(&world.clone, &without);
    assert_eq!(read(), (1, 1, 0));
    // A repository added as it was has its git folder in it.
    let nested = world.clone.join("nested");
    std::fs::create_dir(&nested).unwrap();
    git(&nested, &["init", "--quiet"]);
    commit(&nested, "nested");
    git(&world.clone, &["add", "nested"]);
    git(&world.clone, &["commit", "--quiet", "-m", "nested"]);
    assert_eq!(read(), (2, 1, 0));
}

/// What was not committed is only in the rebase's own folder.
#[test]
fn a_rebase_that_stopped_is_work() {
    let world = World::new();
    world.make();
    let tree = format!("{}/tree", world.folder());
    git(&world.clone, &["worktree", "add", "--quiet", &tree]);
    commit(Path::new(&tree), "one");
    commit(Path::new(&tree), "two");
    std::fs::write(Path::new(&tree).join("a.txt"), "changed\n").unwrap();
    let stopped = owner_git(Path::new(&tree))
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args([
            "rebase",
            "--quiet",
            "--autostash",
            "--exec",
            "false",
            "HEAD~1",
        ])
        .output()
        .unwrap();
    assert!(!stopped.status.success(), "{stopped:?}");
    let read = world.loose("running");
    assert_eq!((read.changes[&tree], read.stashes), (0, 0));
    assert_eq!((read.unfinished, world.loose("stopped").unfinished), (1, 1));
    git(Path::new(&tree), &["rebase", "--abort"]);
    let read = world.loose("running");
    assert_eq!((read.changes[&tree], read.unfinished), (1, 0));
}

/// A run on the clone alone has none of the sandbox's own files.
#[test]
fn the_users_git_settings_change_nothing() {
    let world = World::new();
    world.make();
    let home = world.repo.join("../home");
    std::fs::create_dir_all(home.join(".config/git")).unwrap();
    std::fs::write(home.join(".config/git/ignore"), "new.txt\n").unwrap();
    std::fs::write(home.join(".gitconfig"), "[core]\n\texcludesFile = ~/own\n").unwrap();
    std::fs::write(home.join("own"), "other.txt\n").unwrap();
    for name in ["new.txt", "other.txt"] {
        std::fs::write(world.clone.join(name), "").unwrap();
    }
    let changes = |home: &Path| {
        let clone = world.clone.display().to_string();
        let output = Command::new("/bin/sh")
            .args(["-c", &format!("{INSIDE}{READ}"), "sh", &clone, "running"])
            .env("HOME", home)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("GIT_CONFIG_GLOBAL")
            .output()
            .unwrap();
        let said = String::from_utf8(output.stdout).unwrap();
        holds(&said).unwrap().unwrap().loose.changes[&world.folder()]
    };
    assert_eq!(changes(Path::new("/nonexistent")), 2);
    assert_eq!(changes(&home), 2);
}

/// Its path takes two lines of an answer.
#[test]
fn a_worktree_whose_path_has_a_line_break_is_not_nothing() {
    let world = World::new();
    world.make();
    let tree = format!("{}/../new\nline", world.folder());
    git(
        &world.clone,
        &["worktree", "add", "--quiet", "--detach", &tree],
    );
    std::fs::write(Path::new(&tree).join("new.txt"), "").unwrap();
    world.read(true).unwrap_err();
}

/// Wherever it is cut: none of its answers is the start of another.
#[test]
fn an_answer_cut_short_is_never_taken_for_a_whole_one() {
    let world = World::new();
    let mut answers = vec![world.answer("").unwrap()];
    assert_eq!(holds(&answers[0]).unwrap(), None);
    world.make();
    git(&world.clone, &["branch", "end"]);
    git(&world.clone, &["checkout", "--quiet", "--detach"]);
    git(
        &world.clone,
        &["commit", "--quiet", "--allow-empty", "-m", "loose"],
    );
    std::fs::write(world.clone.join("a.txt"), "changed\n").unwrap();
    git(&world.clone, &["stash", "--quiet"]);
    answers.extend(["", "running", "stopped"].map(|what| world.answer(what).unwrap()));
    for answer in answers {
        holds(&answer).unwrap();
        for end in 0..answer.len() {
            assert!(holds(&answer[..end]).is_err(), "{:?}", &answer[..end]);
        }
    }
    for said in [
        "clone\nwhat 1\nend\n",
        "clone\nchanges x /a\nend\n",
        "clone\ncommit abc\nend\n",
        "clone\nunpushed\nend\n",
        "clone\nunfinished x\nend\n",
        "clone\nchanges 1 /a\u{1b}[31m\nend\n",
        "none\nclone\nend\n",
        "end\n",
        "\nend\n",
    ] {
        assert!(holds(said).is_err(), "{said:?}");
    }
}

#[test]
fn only_the_clone_itself_says_it_has_no_branches() {
    let world = World::new();
    let clone = world.clone.display().to_string();
    git(&world.clone, &["init", "--quiet"]);
    let none = sh(BUNDLE, &[&clone], b"");
    assert_eq!(none.status.code(), Some(NO_BRANCHES), "{none:?}");
    assert!(none.stdout.is_empty());
    // One that is gone or broken did not say so.
    std::fs::remove_file(world.clone.join(".git/HEAD")).unwrap();
    for folder in [clone.as_str(), "/nonexistent/clone"] {
        let failed = sh(BUNDLE, &[folder], b"");
        assert_eq!(failed.status.code(), Some(1), "{failed:?}");
    }
    let world = World::new();
    world.make();
    let bundled = sh(BUNDLE, &[&world.clone.display().to_string()], b"");
    assert!(bundled.status.success(), "{bundled:?}");
    let file = world.repo.join("../out");
    std::fs::write(&file, bundled.stdout).unwrap();
    let said = String::from_utf8(bundled.stderr).unwrap();
    assert_eq!(
        said.trim().parse(),
        Ok(std::fs::metadata(&file).unwrap().len())
    );
    let heads = git(
        &world.repo,
        &["bundle", "list-heads", &file.display().to_string()],
    );
    assert!(heads.ends_with("refs/heads/main"), "{heads}");
}

/// A process killed while it had one leaves it, and git's lock on it.
#[test]
fn a_bundle_a_killed_process_left_goes_with_the_next() {
    let folder = tempfile::tempdir().unwrap();
    let mut ended = Command::new("true").spawn().unwrap();
    ended.wait().unwrap();
    let mut running = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let own = std::process::id();
    let names = |pid: u32| {
        [
            format!(".fetch-{pid}.bundle"),
            format!(".fetch-{pid}.bundle.lock"),
        ]
    };
    let kept = [".fetch-x.bundle", ".update-1.txt", "fetch-1.bundle"].map(str::to_owned);
    let mut live = names(running.id()).to_vec();
    live.extend(kept);
    for name in names(ended.id()).iter().chain(&names(own)).chain(&live) {
        std::fs::write(folder.path().join(name), "").unwrap();
    }
    let path = bundle_file(folder.path(), "fetch");
    running.kill().unwrap();
    running.wait().unwrap();
    assert_eq!(path, folder.path().join(format!(".fetch-{own}.bundle")));
    let mut left: Vec<String> = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    live.sort();
    assert_eq!(left, live);
}

#[test]
fn a_branch_whose_commit_is_not_here_is_unfetched() {
    let world = World::new();
    world.make();
    let known = git(&world.repo, &["rev-parse", "HEAD"]);
    git(&world.clone, &["checkout", "--quiet", "-b", "work"]);
    git(
        &world.clone,
        &["commit", "--quiet", "--allow-empty", "-m", "work"],
    );
    let new = git(&world.clone, &["rev-parse", "HEAD"]);
    let heads = format!("{known}\trefs/heads/main\n{new}\trefs/heads/work\n");
    assert_eq!(unknown_heads(&world.repo, &heads).unwrap(), ["work"]);
    assert!(unknown_heads(&world.repo, "").unwrap().is_empty());
    // Its object alone is not enough: git deletes one that no ref has.
    let clone = world.clone.display().to_string();
    git(
        &world.repo,
        &["fetch", "--quiet", "--no-write-fetch-head", &clone, "work"],
    );
    git(&world.repo, &["cat-file", "-e", &new]);
    assert_eq!(unknown_heads(&world.repo, &heads).unwrap(), ["work"]);
    // The owner looks at it for a while, and then at something else.
    git(&world.repo, &["checkout", "--quiet", "--detach", &new]);
    assert_eq!(unknown_heads(&world.repo, &heads).unwrap(), ["work"]);
    git(&world.repo, &["branch", "mine", &new]);
    assert!(unknown_heads(&world.repo, &heads).unwrap().is_empty());
    for bad in [
        "fatal: not a git repository",
        "\n",
        "abc\trefs/heads/x",
        &format!("{known}\trefs/tags/x"),
        &format!("{known}\trefs/heads/\u{1b}[31mx"),
        &format!("--all{}\trefs/heads/x", &known[5..]),
    ] {
        assert!(unknown_heads(&world.repo, bad).is_err(), "{bad:?}");
    }
}
