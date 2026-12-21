//! Whether this plugin may write the real home's harness configs: not for a person's worker or a scratch or nested state folder.

use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};

/// Fails unless `tools_register` or a `tools_import` removal may write the
/// harness configs. Allowed: `VENDETTA_TEST_HARNESS_HOME` is set (they land
/// there), or the worker is the owner's own: not enrolled as a person's
/// (`vendetta person` sets `VENDETTA_PERSON`), and its state folder is exactly
/// the home's default, `$HOME/.local/state/vendetta`: `XDG_STATE_HOME` unset
/// or the same folder as `$HOME/.local/state`. Any other (a second instance, a
/// custom `XDG_STATE_HOME`, a temp or nested folder) is refused, links
/// resolved, so macOS's `/private/tmp` is `/tmp`. The refusal shows in
/// `vendetta tools status`.
pub fn ensure_writable() -> Result<()> {
    judge(&facts())
}

/// Whether this is the owner's own worker, whose harnesses use the home's real
/// folders and logins: only it runs one of them unasked. Never a test's,
/// whatever `VENDETTA_TEST_HARNESS_HOME` says.
pub fn owners_own() -> bool {
    let facts = facts();
    !facts.test_home && judge(&facts).is_ok()
}

fn facts() -> Facts {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let scratch: Vec<PathBuf> = [
        std::env::temp_dir(),
        "/tmp".into(),
        "/var/tmp".into(),
        "/dev/shm".into(),
    ]
    .iter()
    .map(|folder| resolved(folder))
    .collect();
    let home = PathBuf::from(var("HOME").unwrap_or_default());
    Facts {
        test_home: vendetta_protocol::test_harness_home().is_some(),
        person: var(vendetta_protocol::PERSON_ENV).is_some(),
        default: resolved(&home.join(".local/state/vendetta")),
        state: resolved(&vendetta_protocol_rt::state_directory()),
        scratch,
    }
}

struct Facts {
    test_home: bool,
    person: bool,
    /// The home's default state folder and the worker's, resolved.
    default: PathBuf,
    state: PathBuf,
    /// Temp folders, resolved.
    scratch: Vec<PathBuf>,
}

/// `path` with the links of its longest existing part resolved.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut here = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(here) {
            return rest.iter().rev().fold(real, |real, part| real.join(part));
        }
        match (here.parent(), here.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                here = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether `state` lies in a person's `…/vendetta/people/NAME/state`.
fn in_a_person(state: &Path) -> bool {
    let parts: Vec<&std::ffi::OsStr> = state
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    parts
        .windows(4)
        .any(|window| window[0] == "vendetta" && window[1] == "people" && window[3] == "state")
}

fn judge(facts: &Facts) -> Result<()> {
    if facts.test_home {
        return Ok(());
    }
    let why = if facts.person {
        Some("it is a person's worker")
    } else if facts.state == facts.default {
        None
    } else if facts
        .scratch
        .iter()
        .any(|temp| facts.state.starts_with(temp))
    {
        Some("it is in a temp folder")
    } else if facts.state.starts_with(&facts.default) || in_a_person(&facts.state) {
        Some("it is inside a Vendetta state folder")
    } else {
        Some("it is not the home's default")
    };
    let Some(why) = why else { return Ok(()) };
    bail!(
        "refused: this worker's state folder is {}, and {why}; only the one whose state folder is {} may change the home's harness configs \
         (VENDETTA_TEST_HARNESS_HOME names a scratch folder to write there instead)",
        facts.state.display(),
        facts.default.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(state: &str) -> Facts {
        Facts {
            test_home: false,
            person: false,
            default: "/home/ana/.local/state/vendetta".into(),
            state: state.into(),
            scratch: vec!["/tmp".into(), "/private/tmp".into(), "/var/tmp".into()],
        }
    }

    fn refused(facts: &Facts, why: &str) {
        let error = judge(facts).unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
        assert!(error.contains("VENDETTA_TEST_HARNESS_HOME"));
    }

    #[test]
    fn only_the_homes_default_state_folder_writes() {
        // XDG_STATE_HOME unset, or equal to ~/.local/state: the same folder.
        assert!(judge(&facts("/home/ana/.local/state/vendetta")).is_ok());
        // A container: its own home, the image's XDG_STATE_HOME=/home/agent/.local/state.
        let mut container = facts("/home/agent/.local/state/vendetta");
        container.default = "/home/agent/.local/state/vendetta".into();
        assert!(judge(&container).is_ok());
    }

    #[test]
    fn any_other_state_folder_is_refused_naming_both() {
        for state in [
            "/data/state/vendetta",
            "/home/ana/.local/state/vendetta-dev/vendetta",
            "/home/ana/.local/state/vendetta-2",
        ] {
            refused(&facts(state), "not the home's default");
        }
        let error = judge(&facts("/data/state/vendetta"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("/data/state/vendetta")
                && error.contains("/home/ana/.local/state/vendetta")
        );
    }

    #[test]
    fn a_persons_worker_never_writes_whatever_its_folders() {
        let mut person = facts("/data/state/vendetta");
        person.person = true;
        refused(&person, "a person's worker");
        person.state = "/home/ana/.local/state/vendetta".into();
        refused(&person, "a person's worker");
    }

    #[test]
    fn a_state_folder_inside_another_is_refused() {
        refused(
            &facts("/home/ana/.local/state/vendetta/people/bo/state/vendetta"),
            "inside a Vendetta state folder",
        );
        refused(
            &facts("/mnt/state/vendetta/people/bo/state/vendetta"),
            "inside a Vendetta state folder",
        );
    }

    #[test]
    fn a_temp_folder_is_refused_and_links_are_resolved() {
        refused(&facts("/tmp/t/state/vendetta"), "temp folder");
        refused(&facts("/private/tmp/t/vendetta"), "temp folder");
        // A link into a temp folder is judged by where it leads, as macOS's /tmp is.
        let real = tempfile::tempdir().unwrap();
        let link = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(real.path(), link.path().join("state")).unwrap();
        let mut linked = facts("");
        linked.state = resolved(&link.path().join("state/x/vendetta"));
        linked.scratch = vec![resolved(real.path())];
        refused(&linked, "temp folder");
    }

    #[test]
    fn a_test_home_writes_anywhere() {
        let mut test = facts("/tmp/t/state/vendetta");
        test.test_home = true;
        test.person = true;
        assert!(judge(&test).is_ok());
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

    fn child(home: &Path, state: &Path, test_home: Option<&Path>, person: bool) -> String {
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
            .env_remove("VENDETTA_TEST_HARNESS_HOME")
            .env_remove(vendetta_protocol::PERSON_ENV);
        if person {
            command.env(vendetta_protocol::PERSON_ENV, "bo");
        }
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
        let answer = child(fake.path(), state.path(), None, false);
        assert!(answer.starts_with("refused"), "{answer}");
        assert_eq!(std::fs::read_dir(fake.path()).unwrap().count(), 0);
        // A test home lets it write; the default state folder of the home too.
        assert_eq!(
            child(fake.path(), state.path(), Some(fake.path()), false),
            "wrote"
        );
        std::fs::remove_file(fake.path().join(".harness-config")).unwrap();
        let default = fake.path().join(".local/state");
        assert_eq!(child(fake.path(), &default, None, false), "wrote");
        std::fs::remove_file(fake.path().join(".harness-config")).unwrap();
        // A person's worker never writes, even on the default folder.
        assert!(child(fake.path(), &default, None, true).starts_with("refused"));
        assert!(!fake.path().join(".harness-config").exists());
        // A second instance and a person's worker keep the owner's HOME and write nothing.
        for state in [
            default.join("vendetta-dev"),
            default.join("vendetta/people/bo/state"),
        ] {
            assert!(child(fake.path(), &state, None, false).starts_with("refused"));
            assert!(!fake.path().join(".harness-config").exists());
        }
    }
}
