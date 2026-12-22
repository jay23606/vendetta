//! Files written whole: readers see the old or the new, never part.

use anyhow::{Context, Result};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

/// Write a file through a temporary beside it, so readers see old or new.
/// Each write has a temporary of its own, so concurrent writers of one file
/// never rename each other's away: the last one's stays.
pub fn write_replacing(path: &Path, text: &str, mode: u32) -> Result<()> {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let directory = path.parent().context("No parent")?;
    fs::create_dir_all(directory)?;
    let temporary: PathBuf = directory.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name().context("No file name")?.to_string_lossy(),
        std::process::id(),
        WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let written = fs::write(&temporary, text)
        .and_then(|()| fs::set_permissions(&temporary, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    Ok(written?)
}

/// The path of the binary process `pid` runs when an install has since put
/// another file there (on Linux, or removed it): the process still runs the old one.
pub fn replaced_binary(pid: u32) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let named = vendetta_protocol_rt::process::executable(pid)?;
    let running = vendetta_protocol_rt::process::program(pid).map(|file| (file.dev(), file.ino()));
    replaced(&named, running)
}

/// [`replaced_binary`] of a process whose program is `named`, ending in
/// ` (deleted)` once its file is gone from there, and `running` its device and inode.
fn replaced(named: &Path, running: Option<(u64, u64)>) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let deleted = named
        .to_str()
        .and_then(|text| text.strip_suffix(" (deleted)"))
        .map(PathBuf::from);
    let Some(running) = running else {
        // On Linux it has exited; macOS shows no replaced program's file.
        return deleted.filter(|_| cfg!(target_os = "macos"));
    };
    let path = deleted.unwrap_or_else(|| named.to_owned());
    let same = std::fs::metadata(&path)
        .is_ok_and(|installed| (installed.dev(), installed.ino()) == running);
    (!same).then_some(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_binary_replaced_or_removed_under_a_process_is_named() {
        // A copy of this test, which macOS runs: it kills copies of its own programs.
        let install = tempfile::tempdir().unwrap();
        let binary = install.path().canonicalize().unwrap().join("runs");
        std::fs::copy(std::env::current_exe().unwrap(), &binary).unwrap();
        let mut child = std::process::Command::new(&binary)
            .args([
                "--exact",
                "files::tests::waits_for_its_input_to_end",
                "--ignored",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Its first output: macOS never starts a program whose file goes as it launches.
        let mut started = [0];
        std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut started).unwrap();
        let unchanged = super::replaced_binary(child.id());
        let staged = binary.with_extension("new");
        std::fs::copy(std::env::current_exe().unwrap(), &staged).unwrap();
        std::fs::rename(&staged, &binary).unwrap();
        let replaced = super::replaced_binary(child.id());
        std::fs::remove_file(&binary).unwrap();
        let removed = super::replaced_binary(child.id());
        drop(child.stdin.take());
        child.wait().unwrap();
        assert_eq!(unchanged, None);
        assert_eq!(replaced.as_ref(), Some(&binary));
        // macOS no longer names a program whose file is gone.
        let named = cfg!(not(target_os = "macos")).then_some(&binary);
        assert_eq!(removed.as_ref(), named);
        assert_eq!(super::replaced_binary(child.id()), None);
    }

    #[test]
    #[ignore = "run by a_binary_replaced_or_removed_under_a_process_is_named"]
    fn waits_for_its_input_to_end() {
        std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
    }

    #[test]
    fn a_process_that_exited_while_asked_runs_no_replaced_binary() {
        let path = std::path::Path::new("/usr/bin/vendetta");
        assert_eq!(super::replaced(path, None), None);
    }

    #[test]
    fn concurrent_writers_of_one_file_each_finish() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.json");
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    for _ in 0..50 {
                        super::write_replacing(path, &writer.to_string(), 0o600).unwrap();
                    }
                });
            }
        });
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .parse::<u32>()
                .unwrap()
                < 8
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
