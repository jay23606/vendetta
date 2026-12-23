//! The ssh for git calls that have a time limit. It may use the owner's open
//! shared connection (`ControlMaster`) but never becomes one: a call ended at
//! its limit would then take every other session on it along.
use std::process::Stdio;

/// Where git reads the command from first.
pub const VARIABLE: &str = "GIT_SSH_COMMAND";

/// The owner's ssh command for git with that said; `None` where they set another
/// program, whose options are not ours to know.
pub fn command() -> Option<String> {
    let set = |name| {
        vendetta_instance::var(name)
            .ok()
            .filter(|set| !set.is_empty())
    };
    let owners = set(VARIABLE).or_else(configured);
    if owners.is_none() && set("GIT_SSH").is_some() {
        return None;
    }
    unshared(owners.as_deref().unwrap_or("ssh"))
}

/// `core.sshCommand` outside any repo, as a clone reads it.
fn configured() -> Option<String> {
    let output = vendetta_instance::command("git")
        .args(["config", "--get", "core.sshCommand"])
        .current_dir("/")
        .env_remove("GIT_DIR")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let command = String::from_utf8(output.stdout).ok()?;
    Some(command.trim_end().to_owned()).filter(|command| !command.is_empty())
}

/// Said first: ssh takes an option's first value.
fn unshared(command: &str) -> Option<String> {
    let command = command.trim_start();
    let end = command.find(char::is_whitespace).unwrap_or(command.len());
    let (program, options) = command.split_at(end);
    (program == "ssh" || program.ends_with("/ssh"))
        .then(|| format!("{program} -o ControlMaster=no{options}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owners_command_is_kept_but_never_shares() {
        let kept = [
            ("ssh", Some("ssh -o ControlMaster=no")),
            (
                " /usr/bin/ssh -i ~/.ssh/work -o ControlMaster=auto",
                Some("/usr/bin/ssh -o ControlMaster=no -i ~/.ssh/work -o ControlMaster=auto"),
            ),
            ("~/bin/git-ssh.sh work", None),
            ("plink -batch", None),
        ];
        for (command, expected) in kept {
            assert_eq!(unshared(command).as_deref(), expected, "{command}");
        }
    }
}
