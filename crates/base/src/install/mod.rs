//! Fetching from a source (`source`): the public index, a staged clone,
//! and the config tables an install writes. Plugins and workflows install
//! through it.

pub mod config;
pub mod fetch;
pub mod index;
pub mod record;
use crate::source;

use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::{Duration, Instant},
};
use vendetta_protocol::now_ms_i64 as now_ms;

pub const FETCH_TIME: Duration = Duration::from_secs(5 * 60);
pub const STAGING: &str = ".staging";

/// Installed plugins' folders: `<data>/plugins/NAME/COMMIT/`.
pub fn root() -> PathBuf {
    vendetta_protocol_rt::data_directory().join("plugins")
}

/// Runs `argv` in `cwd` for at most `limit`: its output to stderr, or kept
/// and shown only if it fails when `quiet`.
pub fn run(argv: &[String], cwd: Option<&Path>, limit: Duration, quiet: bool) -> Result<()> {
    let (program, args) = argv.split_first().context("An empty command")?;
    let mut command = vendetta_instance::command(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let log = if quiet {
        let log = tempfile_in(&root().join(STAGING), "log")?;
        let file = std::fs::File::create(&log)?;
        command.stdout(file.try_clone()?).stderr(file);
        Some(log)
    } else {
        command.stdout(std::io::stderr());
        None
    };
    let shown = shell_words(argv);
    let terminal = std::fs::File::open("/dev/tty").is_ok();
    let status = ends_by(&mut command, Instant::now() + limit, terminal)
        .with_context(|| format!("Running `{shown}`"))?;
    let Some(status) = status else {
        if let Some(log) = &log {
            let _ = std::fs::remove_file(log);
        }
        bail!("`{shown}` took over {} minutes", limit.as_secs() / 60);
    };
    let output = log
        .as_ref()
        .map(|log| {
            let text = std::fs::read_to_string(log).unwrap_or_default();
            let _ = std::fs::remove_file(log);
            text
        })
        .unwrap_or_default();
    if !status.success() {
        let tail: Vec<&str> = output.lines().rev().take(12).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        bail!("`{shown}` failed ({status}){}", {
            if tail.is_empty() {
                String::new()
            } else {
                format!(":\n{}", tail.join("\n"))
            }
        });
    }
    Ok(())
}

/// How `command` exited, or `None` when it was ended at `deadline` with all it
/// started. With a terminal it stays in this process's group, the only one git's
/// ssh can ask from, and Ctrl+C reaches it there.
fn ends_by(
    command: &mut Command,
    deadline: Instant,
    terminal: bool,
) -> std::io::Result<Option<ExitStatus>> {
    use vendetta_protocol_rt::{child::OwnedChild, process};
    if !terminal {
        return OwnedChild::spawn_lasting(command)?.wait_until(deadline);
    }
    let mut child = command.spawn()?;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Each looked at once pinned, so its pid is still its own.
    let started: Vec<_> = process::table()
        .into_keys()
        .filter_map(|pid| Some((pid, process::Pinned::pin(pid).ok()?)))
        .filter(|(pid, _)| process::descendant(*pid, child.id()))
        .collect();
    let _ = child.kill();
    for (_, process) in started {
        let _ = process.kill();
    }
    child.wait()?;
    Ok(None)
}

/// A new path in `folder` that nothing holds.
pub fn tempfile_in(folder: &Path, what: &str) -> Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(folder)?;
    Ok(folder.join(format!(
        "{what}-{}-{}-{}",
        std::process::id(),
        now_ms(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )))
}

/// An argv as one would type it.
pub fn shell_words(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| {
            if !arg.is_empty()
                && arg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_./=:@+,".contains(&b))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn a_command_past_its_time_ends_with_what_it_started() {
        for terminal in [false, true] {
            // Its `cat` runs until this test closes its input, or it is killed.
            let (input, _held) = std::io::pipe().unwrap();
            let (mut output, written) = std::io::pipe().unwrap();
            let mut command = vendetta_instance::command("/bin/sh");
            command.args(["-c", "exec 3<&0; cat <&3 & wait"]);
            command.stdin(input).stdout(written);
            let deadline = Instant::now() + Duration::from_millis(300);
            assert!(ends_by(&mut command, deadline, terminal).unwrap().is_none());
            drop(command);
            let (ended, end) = std::sync::mpsc::channel();
            std::thread::spawn(move || ended.send(output.read(&mut [0; 1]).unwrap()));
            assert_eq!(
                end.recv_timeout(Duration::from_secs(10)),
                Ok(0),
                "{terminal}"
            );
        }
    }
}
