//! A VM's network: its own passt (vendetta_vm::net) under the user unit
//! `vendetta-vm-net@NAME.service`, which the domain's vhost-user interface
//! dials. libvirt's passt backend has no way to keep the guest off this
//! host's loopback; this one keeps it off unless the VM is a host whose
//! coordinator listens there. The unit restarts passt on a crash and starts
//! with the user's manager while the VM is marked to start; QEMU waits and
//! reconnects until its socket is there.

use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use vendetta_provision::{Ran, bounded};

#[cfg(test)]
thread_local! {
    /// The stand-in `systemctl` a unit test runs, its thread's alone; its
    /// units go to `units` beside it.
    pub static TEST_PROGRAM: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

fn stand_in() -> Option<PathBuf> {
    #[cfg(test)]
    return TEST_PROGRAM.with_borrow(Clone::clone);
    #[cfg(not(test))]
    None
}
/// The most one `systemctl` call takes.
const DEADLINE: Duration = Duration::from_secs(30);
/// How long passt has to bind its socket.
const READY: Duration = Duration::from_secs(5);

pub fn unit(name: &str) -> String {
    format!("vendetta-vm-net@{name}.service")
}

/// passt's socket for VM `name`, in its runtime folder (0700, the unit's).
pub fn socket(name: &str) -> PathBuf {
    runtime_root().join(name).join("passt.sock")
}

fn runtime_root() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        // SAFETY: getuid has no failure mode.
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })))
        .join("vendetta-vm")
}

/// The unit's text: passt for `name`, its runtime folder made 0700 at start
/// and removed at stop.
pub fn unit_text(passt: &Path, name: &str, host_loopback: bool) -> String {
    let socket = socket(name);
    let runtime = socket.parent().unwrap_or(Path::new("/"));
    let exec = std::iter::once(passt.as_os_str().to_owned())
        .chain(vendetta_vm::net::passt_args(&socket, host_loopback))
        .map(|word| quote(&word.to_string_lossy()))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "# Written by vendetta-provision-vm; replaced at each start.\n\
         [Unit]\n\
         Description=Vendetta VM {name}'s network\n\
         StartLimitIntervalSec=120\n\
         StartLimitBurst=5\n\
         \n\
         [Service]\n\
         Type=simple\n\
         UMask=0077\n\
         ExecStartPre=mkdir -p -m 0700 {runtime}\n\
         ExecStart={exec}\n\
         ExecStopPost=rm -rf {runtime}\n\
         Restart=on-failure\n\
         RestartSec=1\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        runtime = quote(&runtime.display().to_string()),
    )
}

/// A word on a unit's command line: quoted, with systemd's specifiers and
/// variables escaped.
fn quote(word: &str) -> String {
    let mut quoted = String::from("\"");
    for character in word.chars() {
        match character {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            '$' => quoted.push_str("$$"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn systemctl(arguments: &[&str]) -> Result<Ran> {
    let program = stand_in().unwrap_or_else(|| "systemctl".into());
    let mut command = Command::new(program);
    command.arg("--user").args(arguments);
    bounded(command, DEADLINE).context("Run systemctl")
}

fn checked(arguments: &[&str], what: &str) -> Result<()> {
    systemctl(arguments)?.checked(what).map(drop)
}

/// Where the user manager reads its user's units: the entry of its search
/// path under the home folder that ends `systemd/user`, so a caller with its
/// own `XDG_CONFIG_HOME` writes where the manager reads.
fn unit_dir() -> Result<PathBuf> {
    if let Some(program) = stand_in() {
        return Ok(program.with_file_name("units"));
    }
    let home = PathBuf::from(std::env::var_os("HOME").context("No HOME")?);
    let paths = systemctl(&["show", "--property=UnitPath", "--value"])?
        .checked("Reading the user manager's unit path")?;
    Ok(paths
        .split_whitespace()
        .map(PathBuf::from)
        .find(|path| path.starts_with(&home) && path.ends_with("systemd/user"))
        .unwrap_or_else(|| home.join(".config/systemd/user")))
}

/// Writes `name`'s unit, starts it and keeps it starting with the manager,
/// and waits for passt's socket.
pub fn start(passt: &Path, name: &str, host_loopback: bool) -> Result<()> {
    let dir = unit_dir()?;
    let path = dir.join(unit(name));
    let text = unit_text(passt, name, host_loopback);
    let changed = std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str());
    if changed {
        std::fs::create_dir_all(&dir).with_context(|| format!("Create {}", dir.display()))?;
        std::fs::write(&path, &text).with_context(|| format!("Write {}", path.display()))?;
        checked(&["daemon-reload"], "Reloading the user manager")?;
    }
    let unit = unit(name);
    // A unit that gave up restarting starts again only once reset.
    let _ = systemctl(&["reset-failed", &unit]);
    if changed {
        // A passt started from the last text keeps its mapping until restarted.
        checked(&["enable", &unit], "Enabling the VM's network")?;
        checked(&["restart", &unit], "Starting the VM's network")?;
    } else {
        checked(&["enable", "--now", &unit], "Starting the VM's network")?;
    }
    if stand_in().is_some() {
        return Ok(());
    }
    let socket = socket(name);
    let until = Instant::now() + READY;
    while !socket.exists() {
        if Instant::now() > until {
            bail!(
                "passt for {name} was not ready within {READY:?}: see journalctl --user -u {unit}"
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Stops `name`'s passt and keeps it from starting with the manager.
pub fn stop(name: &str) -> Result<()> {
    let unit = unit(name);
    let dir = unit_dir()?;
    if !dir.join(&unit).exists() {
        return Ok(());
    }
    checked(&["disable", "--now", &unit], "Stopping the VM's network")?;
    let _ = systemctl(&["reset-failed", &unit]);
    Ok(())
}

/// Stops `name`'s passt and removes its unit.
pub fn remove(name: &str) -> Result<()> {
    let dir = unit_dir()?;
    let path = dir.join(unit(name));
    if !path.exists() {
        return Ok(());
    }
    stop(name)?;
    std::fs::remove_file(&path).with_context(|| format!("Remove {}", path.display()))?;
    checked(&["daemon-reload"], "Reloading the user manager")
}
