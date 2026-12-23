//! A program whose work counts without the process that started it: a sandbox
//! made, files copied, a login refreshed.
use crate::process::{Pinned, info, table};
use std::{
    collections::HashMap,
    io::Result,
    ops::{Deref, DerefMut},
    process::{Child, Command, ExitStatus},
    time::{Duration, Instant},
};

/// A child that goes on when this process ends, as that may at any time: cut
/// then, it would leave its work half done. Dropped while it runs, as past
/// its time limit, it ends with every process that descends from it. One that
/// does not any more stays, in whatever group: a daemon it started, such as
/// git's credential cache or a shared ssh connection, serves others too.
pub struct LastingChild(Child);

impl Deref for LastingChild {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for LastingChild {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl LastingChild {
    pub fn spawn(command: &mut Command) -> Result<Self> {
        command.spawn().map(Self)
    }

    /// Its exit, or `None` when it still runs at `deadline`.
    pub fn wait_until(&mut self, deadline: Instant) -> Result<Option<ExitStatus>> {
        vendetta_child::until(deadline, || self.0.try_wait())
    }

    fn runs(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }

    /// Ends it and all it started: told to first, killed after `grace`.
    pub fn end(mut self, grace: Duration) {
        if !self.runs() {
            return;
        }
        // Held from before it is told: what it leaves as it ends is no descendant.
        let started = stopped(self.0.id());
        for process in &started {
            let _ = process.terminate();
            let _ = process.resume();
        }
        let _ = self.wait_until(Instant::now() + grace);
        for process in &started {
            let _ = process.kill();
        }
    }
}

impl Drop for LastingChild {
    fn drop(&mut self) {
        if self.runs() {
            for process in stopped(self.0.id()) {
                let _ = process.kill();
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// `root`, not waited for yet, and every process that descends from it, each
/// stopped, so none starts another while the rest are looked for.
fn stopped(root: u32) -> Vec<Pinned> {
    /// One that cannot be stopped, as another user's, may start more for ever.
    const LONGEST: Duration = Duration::from_secs(5);
    let started = Instant::now();
    let mut held = HashMap::new();
    let hold = |held: &mut HashMap<u32, Pinned>, pid: u32, parent: Option<u32>| {
        let Ok(process) = Pinned::pin(pid) else {
            return false;
        };
        // Looked at once pinned: its pid may have become another's since.
        if parent.is_some() && info(pid).map(|(parent, _)| parent) != parent {
            return false;
        }
        let _ = process.stop();
        held.insert(pid, process);
        true
    };
    hold(&mut held, root, None);
    loop {
        let table = table();
        let mut any = false;
        loop {
            let new: Vec<_> = table
                .iter()
                .map(|(pid, (parent, _))| (*pid, *parent))
                .filter(|(pid, parent)| !held.contains_key(pid) && held.contains_key(parent))
                .collect();
            let mut more = false;
            for (pid, parent) in new {
                more |= hold(&mut held, pid, Some(parent));
            }
            if !more {
                break;
            }
            any = true;
        }
        if !any || started.elapsed() > LONGEST {
            return held.into_values().collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        process::{ChildStdin, ChildStdout, Stdio},
        sync::mpsc,
    };

    const SOON: Duration = Duration::from_secs(10);

    /// A shell running `script`, once that has said `up`.
    fn sh(script: &str) -> (LastingChild, ChildStdin, ChildStdout) {
        let mut command = vendetta_instance::command("/bin/sh");
        command.args(["-c", script]);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = LastingChild::spawn(&mut command).unwrap();
        let (stdin, mut stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut up = [0; 3];
        stdout.read_exact(&mut up).unwrap();
        assert_eq!(&up, b"up\n");
        (child, stdin, stdout)
    }

    /// The rest of the output, once nothing holds it open any more.
    fn rest(mut stdout: ChildStdout) -> String {
        let (sender, read) = mpsc::channel();
        std::thread::spawn(move || {
            let mut said = String::new();
            let _ = stdout.read_to_string(&mut said);
            let _ = sender.send(said);
        });
        read.recv_timeout(SOON).expect("something was left running")
    }

    #[test]
    fn all_that_descends_from_it_ends_with_it() {
        // Its input stays open, so only the end of a process closes the output.
        let nested = "exec 3<&0; (cat <&3 & wait) & echo up; wait";
        let (child, _stdin, stdout) = sh(nested);
        drop(child);
        assert_eq!(rest(stdout), "");

        let (child, _stdin, stdout) = sh(nested);
        child.end(SOON);
        assert_eq!(rest(stdout), "");
    }

    #[test]
    fn one_that_keeps_starting_others_leaves_none() {
        let (child, _stdin, stdout) =
            sh("exec 3<&0; i=0; while :; do cat <&3 & i=$((i+1)); [ $i = 5 ] && echo up; done");
        drop(child);
        assert_eq!(rest(stdout), "");
    }

    #[test]
    fn what_ignores_being_told_is_killed() {
        let (child, _stdin, stdout) =
            sh("trap '' TERM; exec 3<&0; (cat <&3; cat <&3) & echo up; wait; wait");
        child.end(Duration::from_millis(20));
        assert_eq!(rest(stdout), "");
    }

    /// In its group still, as git's credential cache is, but nobody's child.
    #[test]
    fn a_daemon_it_started_stays() {
        let daemon = "exec 3<&0; (sh -c 'read -r line <&3; echo \"$line\"' &); ";
        for tell in [false, true] {
            // Its middle shell is gone, and so the daemon another's, once `up` is said.
            let (child, mut stdin, stdout) = sh(&format!("{daemon} echo up; cat >&2"));
            if tell {
                child.end(SOON);
            } else {
                drop(child);
            }
            stdin.write_all(b"served\n").unwrap();
            drop(stdin);
            assert_eq!(rest(stdout), "served\n", "told: {tell}");
        }
    }
}
