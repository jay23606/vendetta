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

    fn read(&self, changes: bool) -> Result<Option<Holds>> {
        let clone = self.clone.display().to_string();
        let output = sh(READ, &[&clone, if changes { "changes" } else { "" }], b"");
        ensure!(output.status.success(), "{output:?}");
        holds(&String::from_utf8(output.stdout)?, changes)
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
    assert!(error.contains("no .git"), "{error}");
    // So is a clone git cannot read, and a folder that cannot be entered.
    std::fs::create_dir(world.clone.join(".git")).unwrap();
    world.read(false).unwrap_err();
    let gone = sh(READ, &["/nonexistent/clone", ""], b"");
    assert!(!gone.status.success() && gone.stdout.is_empty(), "{gone:?}");
}

#[test]
fn a_clones_branches_and_changes_are_read() {
    let world = World::new();
    world.make();
    git(&world.clone, &["branch", "work/two"]);
    let sha = git(&world.repo, &["rev-parse", "HEAD"]);
    let heads = format!("{sha}\trefs/heads/main\n{sha}\trefs/heads/work/two\n");
    let read = |changes| world.read(changes).unwrap().unwrap();
    assert_eq!(
        read(false),
        Holds {
            heads: heads.clone(),
            changes: None
        }
    );
    assert_eq!(
        read(true),
        Holds {
            heads: heads.clone(),
            changes: Some(0)
        }
    );
    std::fs::write(world.clone.join("a.txt"), "changed\n").unwrap();
    std::fs::write(world.clone.join("changes 7"), "").unwrap();
    assert_eq!(
        read(true),
        Holds {
            heads,
            changes: Some(2)
        }
    );
}

#[test]
fn an_answer_cut_short_is_never_no_clone() {
    assert_eq!(holds("none\n", true).unwrap(), None);
    for (said, changes) in [
        ("", false),
        ("", true),
        ("clo", false),
        ("clone\n", true),
        ("clone\nchanges ", true),
        ("clone\nchanges x", true),
    ] {
        assert!(holds(said, changes).is_err(), "{said:?}");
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
