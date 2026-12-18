//! Small helpers: running a program for its output, allocated bytes, and
//! files written whole.

use anyhow::{Context, Result, bail};
use std::{
    ffi::OsStr,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};

/// How long a quick program may take: creating or removing a container, a
/// qcow2 overlay, reading a seed.
pub(crate) const QUICK: Duration = Duration::from_secs(120);

/// How long a program over a whole image may take: exporting it, reading or
/// unpacking its tar, making a filesystem from it. Some gigabytes on a small
/// host's disk take minutes; one stuck for this long is not going to end.
pub(crate) const WHOLE_IMAGE: Duration = Duration::from_secs(30 * 60);

/// Runs `program args…`, killed past `deadline`; its stdout, or an error
/// naming it with the end of what it printed.
pub(crate) fn run<I, S>(program: impl AsRef<OsStr>, args: I, deadline: Duration) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let program = program.as_ref();
    let args: Vec<_> = args
        .into_iter()
        .map(|arg| arg.as_ref().to_owned())
        .collect();
    let named = || {
        std::iter::once(program)
            .chain(args.iter().map(|arg| arg.as_os_str()))
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut command = vendetta_instance::command(program);
    command.args(&args);
    let ran = vendetta_provision::bounded_whole(command, deadline)
        .with_context(|| format!("Running {}", named()))?;
    if ran.code != 0 {
        bail!(
            "{} failed (exit {}): {}",
            named(),
            ran.code,
            ran.stderr.trim()
        );
    }
    Ok(ran.stdout)
}

/// Allocated bytes (`st_blocks`) under `path`, a file or a folder; symbolic
/// links are not followed, and a missing path holds none.
pub fn allocated(path: &Path) -> Result<u64> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
    };
    let mut total = metadata.blocks() * 512;
    if metadata.is_dir() {
        for entry in std::fs::read_dir(path)? {
            total += allocated(&entry?.path())?;
        }
    }
    Ok(total)
}

/// Writes `bytes` to `path` through a temporary file beside it, with `mode`.
pub(crate) fn write_file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.with_context(|| format!("Writing {}", path.display()))
}

/// `bytes` as refusals print sizes: GiB with one decimal, MiB below one GiB.
pub(crate) fn human(bytes: u64) -> String {
    let (value, unit) = if bytes >= 1 << 30 {
        (bytes as f64 / f64::from(1u32 << 30), "GiB")
    } else {
        (bytes as f64 / f64::from(1u32 << 20), "MiB")
    };
    if (value - value.round()).abs() < 0.05 {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

/// Hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::run;
    use std::time::{Duration, Instant};

    #[test]
    fn a_program_past_its_deadline_is_named_with_what_it_printed() {
        let started = Instant::now();
        let error = run(
            "sh",
            [
                "-c",
                "echo unpacked half; echo stuck on a lock >&2; exec tail -f /dev/null",
            ],
            Duration::from_millis(300),
        )
        .unwrap_err();
        let text = format!("{error:#}");
        assert!(
            text.starts_with("Running sh -c echo unpacked half;"),
            "{text}"
        );
        assert!(text.contains("timed out after 0 s"), "{text}");
        assert!(text.contains("unpacked half"), "{text}");
        assert!(text.contains("stuck on a lock"), "{text}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_failed_program_is_named_with_its_exit_and_error() {
        let error = run(
            "sh",
            ["-c", "echo no space >&2; exit 3"],
            Duration::from_secs(30),
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "sh -c echo no space >&2; exit 3 failed (exit 3): no space"
        );
        assert_eq!(
            run("sh", ["-c", "echo made"], Duration::from_secs(30)).unwrap(),
            "made\n"
        );
    }
}
