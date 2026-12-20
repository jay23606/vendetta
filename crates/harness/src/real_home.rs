//! Whether this plugin may write the real home's harness configs: only when its worker's state folder is the home's default.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};

/// Folders a test or scratch worker keeps its state under.
const SCRATCH: [&str; 3] = ["/tmp", "/dev/shm", "/var/tmp"];

/// Fails unless `tools_register` or a `tools_import` removal may write the
/// harness configs: `VENDETTA_TEST_HARNESS_HOME` is set (they land there), or
/// the worker's state folder, which the plugin inherits, is the default of the
/// home it writes to.
pub(crate) fn ensure_writable() -> Result<()> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    judge(
        var("VENDETTA_TEST_HARNESS_HOME").is_some(),
        var("HOME"),
        var("XDG_STATE_HOME"),
        &vendetta_protocol::state_directory(),
        &std::env::temp_dir(),
    )
}

fn judge(
    test_home: bool,
    home: Option<OsString>,
    xdg_state: Option<OsString>,
    state: &Path,
    temp: &Path,
) -> Result<()> {
    if test_home {
        return Ok(());
    }
    let default = PathBuf::from(home.unwrap_or_default()).join(".local/state/vendetta");
    // A set XDG_STATE_HOME is the owner's real one unless it sits in scratch space.
    let chosen = xdg_state.is_some()
        && state == PathBuf::from(xdg_state.unwrap_or_default()).join("vendetta")
        && !state.starts_with(temp)
        && !SCRATCH.iter().any(|root| state.starts_with(root));
    if state == default || chosen {
        return Ok(());
    }
    bail!(
        "refused: this worker's state folder is {}, not the default {}, so it may not change the home's harness configs; \
         set VENDETTA_TEST_HARNESS_HOME to a scratch folder to write there instead",
        state.display(),
        default.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(test_home: bool, state: &str, xdg: Option<&str>) -> Result<()> {
        judge(
            test_home,
            Some("/home/ana".into()),
            xdg.map(Into::into),
            Path::new(state),
            Path::new("/tmp"),
        )
    }

    #[test]
    fn the_homes_default_state_folder_writes() {
        assert!(run(false, "/home/ana/.local/state/vendetta", None).is_ok());
        assert!(run(false, "/home/ana/state/vendetta", Some("/home/ana/state")).is_ok());
    }

    #[test]
    fn another_state_folder_is_refused() {
        let error = run(false, "/tmp/t/state/vendetta", Some("/tmp/t/state")).unwrap_err();
        assert!(error.to_string().contains("VENDETTA_TEST_HARNESS_HOME"));
        assert!(run(false, "/srv/two/vendetta", None).is_err());
        assert!(run(false, "/home/ana/.local/state/vendetta-2", None).is_err());
    }

    #[test]
    fn a_test_home_writes_anywhere() {
        assert!(run(true, "/tmp/t/state/vendetta", Some("/tmp/t/state")).is_ok());
    }

    use crate::{Plugin, harness::Harness, served::Served, wire::*};
    use serde_json::json;
    use vendetta_protocol::Declaration;

    /// A harness whose registration writes `$HOME/.harness-config`.
    struct Writes;

    impl Plugin for Writes {
        fn id(&self) -> &'static str {
            "writes"
        }
        fn declaration(&self) -> Declaration {
            serde_json::from_value(json!({
                "id": "writes", "name": "Writes",
                "icon": {"glyph": "W", "fallback": "Writes", "color": "#000000"},
                "capabilities": ["tools"],
                "detect": {"names": ["writes"]},
            }))
            .unwrap()
        }
        fn tools_register(&self, request: &RegisterRequest) -> Result<Registered> {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap());
            std::fs::write(
                home.join(".harness-config"),
                request.dir.to_string_lossy().as_bytes(),
            )?;
            Ok(Registered {
                registered: !request.gone,
                removed: request.gone,
                how: "wrote".into(),
                ..Registered::default()
            })
        }
    }

    const CHILD: &str = "VENDETTA_TEST_REAL_HOME_CHILD";

    /// The child of the next test: runs under a fake HOME and a scratch state folder.
    #[test]
    fn child_registers() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        let request = RegisterRequest {
            target: "host".into(),
            dir: "/tmp/target".into(),
            gone: false,
        };
        let answer = Served::new(&Writes).tools_register(&request);
        println!(
            "ANSWER {}",
            answer.map_or_else(|error| format!("{error:#}"), |done| done.how)
        );
    }

    fn child(home: &Path, state: &Path, test_home: Option<&Path>) -> String {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "real_home::tests::child_registers",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .env("HOME", home)
            .env("XDG_STATE_HOME", state)
            .env("VENDETTA_TEST_DIRS", "inherit")
            .env_remove("VENDETTA_TEST_HARNESS_HOME");
        if let Some(test_home) = test_home {
            command.env("VENDETTA_TEST_HARNESS_HOME", test_home);
        }
        let out = command.output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|line| line.split_once("ANSWER ").map(|(_, rest)| rest.to_owned()))
            .unwrap_or_else(|| panic!("no answer: {out:?}"))
    }

    #[test]
    fn a_worker_with_a_scratch_state_folder_writes_nothing_under_the_home() {
        let fake = tempfile::tempdir().unwrap();
        let state = tempfile::tempdir().unwrap();
        let answer = child(fake.path(), state.path(), None);
        assert!(answer.starts_with("refused"), "{answer}");
        assert_eq!(std::fs::read_dir(fake.path()).unwrap().count(), 0);
        // A test home lets it write; the default state folder of the home too.
        assert_eq!(child(fake.path(), state.path(), Some(fake.path())), "wrote");
        std::fs::remove_file(fake.path().join(".harness-config")).unwrap();
        let default = fake.path().join(".local/state");
        assert_eq!(child(fake.path(), &default, None), "wrote");
    }
}
