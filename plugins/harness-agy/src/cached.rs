//! What an `agy` command printed, read again in the background at most every
//! so often: `agy models` and `agy usage` ask Google's servers, so a caller
//! never waits on one and takes the last reading.

use std::{
    io::Read,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

/// How long one run may take before it is killed.
const RUN_LIMIT: Duration = Duration::from_secs(20);
/// The most of its output kept.
const MAX_OUTPUT: u64 = 1024 * 1024;

pub struct Cached {
    arguments: &'static [&'static str],
    every: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    output: Option<(String, i64)>,
    started: Option<Instant>,
    running: bool,
}

impl Cached {
    pub const fn new(arguments: &'static [&'static str], every: Duration) -> Self {
        Self {
            arguments,
            every,
            state: Mutex::new(State {
                output: None,
                started: None,
                running: false,
            }),
        }
    }

    /// The last output and when it was read (ms), starting a new read in the
    /// background when it is older than its period.
    pub fn get(&'static self) -> Option<(String, i64)> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let due = state
            .started
            .is_none_or(|started| started.elapsed() >= self.every);
        if due && !state.running {
            state.running = true;
            state.started = Some(Instant::now());
            let spawned = std::thread::Builder::new()
                .name("agy-read".into())
                .spawn(move || {
                    let output = run(self.arguments);
                    let mut state = self
                        .state
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    state.running = false;
                    if let Some(output) = output {
                        state.output = Some((output, chrono::Utc::now().timestamp_millis()));
                    }
                });
            if spawned.is_err() {
                state.running = false;
            }
        }
        state.output.clone()
    }
}

/// Where agy's agents go while this host takes the coordinator's login
/// (#299): its token file holds the worker's bridge key
/// (`src/worker/login_bridge.rs`), so `agy models` and `agy usage` go to the
/// bridge as its agents do, and read the login they run on.
pub fn bridge_environment(
    home: &std::path::Path,
    state: &std::path::Path,
) -> Vec<(String, String)> {
    let stored = std::fs::read(home.join(".gemini/antigravity-cli/antigravity-oauth-token"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let placeholder = stored
        .as_ref()
        .and_then(|stored| stored["token"]["access_token"].as_str());
    let bridge = std::fs::read(state.join("coordinator/login-bridge.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    let (Some(placeholder), Some(bridge)) = (placeholder, bridge) else {
        return Vec::new();
    };
    let (Some(port), Some(key)) = (bridge["port"].as_u64(), bridge["agy_key"].as_str()) else {
        return Vec::new();
    };
    if placeholder != key {
        return Vec::new();
    }
    let origin = format!("http://127.0.0.1:{port}");
    vec![
        ("CLOUD_CODE_URL".into(), origin.clone()),
        (
            "USER_INFO_OVERRIDE_URL".into(),
            format!("{origin}/userinfo"),
        ),
        ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into()),
    ]
}

/// `agy ARGUMENTS`'s standard output when it succeeds within the limit.
fn run(arguments: &[&str]) -> Option<String> {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut command = Command::new("agy");
    command
        .args(arguments)
        .envs(bridge_environment(
            &home,
            &vendetta_protocol_rt::state_directory(),
        ))
        // Each probe otherwise may start agy's self-updater, about 190 MB, in
        // the worker's group.
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1")
        // `agy models` starts agy processes of its own: none is an agent.
        .env(vendetta_protocol::INTERNAL_ENV, "1")
        .current_dir(std::env::temp_dir());
    run_bounded(command, RUN_LIMIT)
}

struct ProbeGroup {
    child: std::process::Child,
    unit: Option<String>,
}

impl Drop for ProbeGroup {
    fn drop(&mut self) {
        // Kill the whole process group and stop any systemd scope so helpers
        // that called setsid() never outlive a timeout.
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.child.id() as libc::pid_t), libc::SIGKILL);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(scope) = &self.unit {
            #[allow(clippy::disallowed_methods)]
            let _ = Command::new("systemctl")
                .args(["--user", "stop", scope])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn scope_unit(command: &Command) -> Option<String> {
    command.get_args().find_map(|arg| {
        arg.to_str()?
            .strip_prefix("--unit=")
            .map(|name| format!("{name}.scope"))
    })
}

fn wrap_for_group(inner: Command, scope: Option<&str>) -> Command {
    let trap = match scope {
        Some(scope) => {
            format!(
                "systemctl --user stop '{scope}' >/dev/null 2>&1 || true; kill -9 -$$ 2>/dev/null"
            )
        }
        None => "kill -9 -$$ 2>/dev/null".to_owned(),
    };
    #[allow(clippy::disallowed_methods)]
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(format!(
            "trap '{trap}' TERM INT; \"$@\" & pid=$!; wait $pid"
        ))
        .arg("_")
        .arg(inner.get_program())
        .args(inner.get_args());
    for (key, value) in inner.get_envs() {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    if let Some(dir) = inner.get_current_dir() {
        command.current_dir(dir);
    }
    command
}

fn run_bounded(inner: Command, limit: Duration) -> Option<String> {
    // A probe takes about 256 MB: in a scope of its own, not the worker's service.
    // The group wrapper stays outside systemd-run so PR_SET_PDEATHSIG reaches it.
    let scoped = vendetta_instance::own_unit(inner, "agy-probe");
    let unit = scope_unit(&scoped);
    let mut command = wrap_for_group(scoped, unit.as_deref());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // It ends with the plugin: left running, it writes into the state the worker leaves.
    #[cfg(target_os = "linux")]
    {
        let parent = std::process::id() as libc::pid_t;
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0
                    || libc::getppid() != parent
                {
                    return Err(std::io::Error::other("Parent exited"));
                }
                Ok(())
            });
        }
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut child = ProbeGroup { child, unit };
    let stdout = child.child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        stdout.take(MAX_OUTPUT).read_to_string(&mut text).ok()?;
        Some(text)
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => break None,
        }
    };
    drop(child);
    let text = reader.join().ok().flatten()?;
    status.filter(|status| status.success()).map(|_| text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_reads_through_the_bridge_only_on_its_key() {
        let home = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let slot = home
            .path()
            .join(".gemini/antigravity-cli/antigravity-oauth-token");
        std::fs::create_dir_all(slot.parent().unwrap()).unwrap();
        std::fs::create_dir_all(state.path().join("coordinator")).unwrap();
        std::fs::write(
            state.path().join("coordinator/login-bridge.json"),
            r#"{"port":4123,"codex_key":"at-vendetta-c","agy_key":"vendetta-agy-k"}"#,
        )
        .unwrap();
        assert!(bridge_environment(home.path(), state.path()).is_empty());
        std::fs::write(&slot, r#"{"token":{"access_token":"ya29.own"}}"#).unwrap();
        assert!(bridge_environment(home.path(), state.path()).is_empty());
        std::fs::write(&slot, r#"{"token":{"access_token":"vendetta-agy-k"}}"#).unwrap();
        assert_eq!(
            bridge_environment(home.path(), state.path()),
            [
                (
                    "CLOUD_CODE_URL".to_owned(),
                    "http://127.0.0.1:4123".to_owned()
                ),
                (
                    "USER_INFO_OVERRIDE_URL".to_owned(),
                    "http://127.0.0.1:4123/userinfo".to_owned()
                ),
                (
                    "AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_owned(),
                    "1".to_owned()
                ),
            ]
        );
    }

    fn process_alive(pid: u32) -> bool {
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    fn wait_gone(pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if !process_alive(pid) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("process {pid} survived");
    }

    #[test]
    fn timeout_stops_probe_and_its_helper_processes() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("helper.pid");
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!(
            "sleep 30 >/dev/null 2>&1 & echo $! > '{}'; wait",
            pid_file.display()
        ));
        assert!(run_bounded(command, Duration::from_millis(250)).is_none());
        let helper: u32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        wait_gone(helper);
    }

    #[test]
    #[ignore]
    fn probe_parent_helper_for_death_test() {
        let pid_file = std::env::var_os("AGY_PROBE_TEST_PID_FILE").unwrap();
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!(
            "sleep 30 >/dev/null 2>&1 & echo $! > '{}'; wait",
            std::path::Path::new(&pid_file).display()
        ));
        let _ = run_bounded(command, Duration::from_secs(30));
    }

    #[test]
    fn plugin_exit_stops_probe_and_its_helper_processes() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("helper.pid");
        let mut plugin = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cached::tests::probe_parent_helper_for_death_test",
                "--ignored",
            ])
            .env("AGY_PROBE_TEST_PID_FILE", &pid_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let helper: u32 = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "helper did not write its pid");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(process_alive(helper));
        let _ = plugin.kill();
        let _ = plugin.wait();
        wait_gone(helper);
    }

    #[test]
    fn timeout_stops_setsid_helper_in_probe_scope() {
        if !vendetta_instance::scopes_work() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("setsid-helper.pid");
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!(
            "setsid sleep 30 </dev/null >/dev/null 2>&1 & echo $! > '{}'; wait",
            pid_file.display()
        ));
        assert!(run_bounded(command, Duration::from_millis(300)).is_none());
        let helper: u32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        wait_gone(helper);
    }

    #[test]
    #[ignore]
    fn probe_parent_setsid_helper_for_death_test() {
        let pid_file = std::env::var_os("AGY_PROBE_TEST_PID_FILE").unwrap();
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!(
            "setsid sleep 30 </dev/null >/dev/null 2>&1 & echo $! > '{}'; wait",
            std::path::Path::new(&pid_file).display()
        ));
        let _ = run_bounded(command, Duration::from_secs(30));
    }

    #[test]
    fn plugin_exit_stops_setsid_helper_in_probe_scope() {
        if !vendetta_instance::scopes_work() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("setsid-helper.pid");
        let mut plugin = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cached::tests::probe_parent_setsid_helper_for_death_test",
                "--ignored",
            ])
            .env("AGY_PROBE_TEST_PID_FILE", &pid_file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let helper: u32 = loop {
            if let Ok(text) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = text.trim().parse()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "helper did not write its pid");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(process_alive(helper));
        let _ = plugin.kill();
        let _ = plugin.wait();
        wait_gone(helper);
    }
}
