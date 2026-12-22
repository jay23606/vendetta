//! The clone of a sandbox that mounts nothing of this host's (an SSH host's,
//! a VM's): a volume there, made inside once from a bundle of the owner's
//! repository, read inside, its branches moved as bundles. The scripts run
//! the image's own programs, by its own `PATH`, and what a sandbox answers is
//! only ever parsed. An answer that did not come is an error, never "none".

use super::{
    Sandbox,
    provisioner::{RunOnce, Runtime},
    ssh_hosts::{BUNDLE_TIME, Sent, run, send},
};
use anyhow::{Context, Result, bail, ensure};
use std::{fs::File, path::Path, process::Command, process::Stdio, time::Duration};

/// How long reading the clone may take: a stopped VM's boots a VM first.
const READ_TIME: Duration = Duration::from_secs(60);

/// Whether the clone is there, as each start asks: only `made` says so, and
/// anything else leaves it to [`MAKE`], which looks for itself.
const LOOK: &str = r#"PATH=/usr/bin:/bin
cd "$1" 2>/dev/null && [ -e .git ] && ! [ -e .vendetta-clone.whole ] && echo made
exit 0"#;

/// Makes the clone in `$1`, its origin `$2`, from the bundle `$f`. One at a
/// time, by a lock on the folder that a run whose connection is gone holds
/// too, and a clone already there is left as it is. It is made whole aside, its origin set, then moved in, `.git` last: a
/// folder with a `.git` holds a finished clone, and the sandbox's worker never
/// sees one naming the bundle, which it would file as a local project. A try
/// cut off while cloning is made again; one cut off while moving goes on. A
/// file already in the way stays: what is missing under it is written.
const MAKE: &str = r#"PATH=/usr/bin:/bin
cd "$1" && exec 9<. && flock 9 || exit 1
p=.vendetta-clone t=.vendetta-clone.whole
if [ -e .git ] || [ -L .git ]; then rm -rf "$p" "$t"; exit; fi
if ! [ -e "$t" ]; then
  rm -rf "$p" && git clone --quiet --no-tags "$f" "$p" \
    && git -C "$p" remote set-url origin "$2" && mv -T "$p" "$t" || exit 1
fi
for e in "$t"/* "$t"/.[!.]* "$t"/..?*; do
  n=${e##*/}
  [ "$n" != .git ] && ! [ -e "$n" ] && ! [ -L "$n" ] || continue
  [ -e "$e" ] || [ -L "$e" ] || continue
  mv -T "$e" "$n" || exit 1
done
in_it() { git --git-dir="$t/.git" --work-tree=. "$@"; }
in_it ls-files -z --deleted | in_it checkout-index -z --stdin
left=$(in_it ls-files --deleted) && [ -z "$left" ] || exit 1
mv -T "$t/.git" .git && rm -rf "$t""#;

/// Says what the folder `$1` holds: `none` when no clone was ever finished
/// there, else `clone`, its branches as `SHA<tab>REF`, and with `$2`
/// `changes N`, its uncommitted changes. Files with no `.git` beside them are
/// nobody's to call nothing.
const READ: &str = r#"PATH=/usr/bin:/bin
cd "$1" || exit 1
if ! [ -e .git ]; then
  there=$(ls -A) || exit 1
  if [ -e .vendetta-clone.whole ] \
    || ! printf "%s\n" "$there" | grep -qvxF -e "" -e lost+found -e .vendetta-clone; then
    echo none; exit 0
  fi
  echo "its folder holds files but no .git" >&2; exit 1
fi
echo clone
git for-each-ref --format="%(objectname)%09%(refname)" refs/heads/ || exit 1
[ -n "$2" ] || exit 0
s=$(git --no-optional-locks status --porcelain --untracked-files=all) || exit 1
echo "changes $(printf %s "$s" | grep -c "")""#;

/// The bundle of its branches on stdout, its length last on stderr; exit 3,
/// alone, says it has none.
const BUNDLE: &str = r#"PATH=/usr/bin:/bin
cd "$1" || exit 1
any=$(git for-each-ref --count=1 --format=x refs/heads/) || exit 1
[ -n "$any" ] || exit 3
f=$(mktemp) || exit 1
trap "rm -f $f" EXIT
git bundle create --quiet "$f" --branches && cat "$f" && wc -c < "$f" >&2 || exit 1"#;
const NO_BRANCHES: i32 = 3;

/// Fetches `$2` from the bundle `$f`.
const FETCH: &str = r#"PATH=/usr/bin:/bin
cd "$1" && git fetch --quiet --no-tags "$f" "$2""#;

/// Where the clone is read.
#[derive(Clone, Copy)]
pub(crate) enum At<'a> {
    /// In the sandbox, which runs.
    Running,
    /// In a throwaway run of this image on the clone's volume, with no network.
    Image(&'a str),
}

/// What a finished clone holds.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Holds {
    /// Its branches, as `SHA<tab>refs/heads/NAME` lines.
    pub heads: String,
    /// Its uncommitted changes, when asked for.
    pub changes: Option<usize>,
}

/// Makes the clone in the running sandbox, its origin `origin`, else the
/// owner's repository's path, as a local clone's. A clone there already is
/// left as it is.
pub(crate) fn make(runtime: &Runtime, sandbox: &Sandbox, origin: Option<&str>) -> Result<()> {
    let clone = sandbox.clone.display().to_string();
    let container = &sandbox.container;
    let made = runtime
        .exec(container, None, &["/bin/sh", "-c", LOOK, "sh", &clone])?
        .checked("Looking for the clone")?;
    if made.trim() == "made" {
        return Ok(());
    }
    // The volume's folder is root's when made; the clone is the image user's.
    // A VM's volume is ext4, with its own empty lost+found.
    runtime
        .exec_root(
            container,
            &[
                "/bin/sh",
                "-c",
                "rmdir \"$1/lost+found\" 2>/dev/null; chown agent:agent \"$1\"",
                "sh",
                &clone,
            ],
        )?
        .checked("Giving the clone's volume to the image's user")?;
    let bundle = sandbox.directory.join(".clone.bundle");
    let mut create = owner_git(&sandbox.repo);
    create
        .args(["bundle", "create", "--quiet"])
        .arg(&bundle)
        .args(["HEAD", "--branches"]);
    let result = (|| {
        super::container::run(create, "Bundling your repository")?;
        let origin = origin
            .map(str::to_owned)
            .unwrap_or_else(|| sandbox.repo.display().to_string());
        send(
            runtime,
            sandbox,
            Sent {
                input: &bundle,
                script: MAKE,
                args: &[&clone, &origin],
                root: false,
                deadline: BUNDLE_TIME,
                what: "Cloning inside the sandbox",
            },
        )
    })();
    let _ = std::fs::remove_file(&bundle);
    result
}

/// What the clone holds, with its uncommitted changes when `changes`; `None`
/// when no clone was ever finished there.
pub(crate) fn read(
    runtime: &Runtime,
    sandbox: &Sandbox,
    at: At<'_>,
    changes: bool,
) -> Result<Option<Holds>> {
    let clone = sandbox.clone.display().to_string();
    let changes = if changes { "changes" } else { "" };
    let arguments = ["-c", READ, "sh", &clone, changes];
    let ran = match at {
        At::Running => {
            let mut command = vec!["/bin/sh"];
            command.extend(arguments);
            runtime.exec(&sandbox.container, None, &command)?
        }
        At::Image(image) => runtime.run_once(RunOnce {
            user: None,
            image,
            entrypoint: "/bin/sh",
            args: &arguments,
            binds: Vec::new(),
            volumes: vec![vendetta_provision::Volume {
                volume: sandbox.clone_volume.clone(),
                path: clone.clone(),
            }],
            network: false,
            deadline: READ_TIME,
        })?,
    };
    holds(&ran.checked("Reading the clone")?, !changes.is_empty())
}

/// [`READ`]'s answer. One cut short is an error.
fn holds(said: &str, changes: bool) -> Result<Option<Holds>> {
    let Some(rest) = said.strip_prefix("clone\n") else {
        ensure!(said.trim() == "none", "The clone's answer was not whole");
        return Ok(None);
    };
    if !changes {
        return Ok(Some(Holds {
            heads: rest.to_owned(),
            changes: None,
        }));
    }
    let (heads, count) = rest
        .rsplit_once("changes ")
        .context("The clone's answer was not whole")?;
    Ok(Some(Holds {
        heads: heads.to_owned(),
        changes: Some(
            count
                .trim()
                .parse()
                .context("The clone's answer was not whole")?,
        ),
    }))
}

/// A bundle of the clone's branches in `into`, made inside the running
/// sandbox; `false` when it has none, which only the clone itself says.
pub(crate) fn bundle_out(runtime: &Runtime, sandbox: &Sandbox, into: &Path) -> Result<bool> {
    let clone = sandbox.clone.display().to_string();
    let command = runtime.pipe_command(
        &sandbox.container,
        false,
        &["/bin/sh", "-c", BUNDLE, "sh", &clone],
    )?;
    let what = "Bundling the sandbox's branches";
    let ended = run(
        command,
        Stdio::null(),
        File::create(into)?.into(),
        BUNDLE_TIME,
        what,
    )?;
    let came = std::fs::metadata(into)?.len();
    if ended.code == NO_BRANCHES && came == 0 {
        return Ok(false);
    }
    let sent = ended.said.trim().parse();
    ended.checked(what)?;
    ensure!(sent == Ok(came), "{what} failed: they came cut short");
    Ok(true)
}

/// Sends `bundle` in, where the sandbox fetches `refspec` from it itself.
pub(crate) fn bundle_in(
    runtime: &Runtime,
    sandbox: &Sandbox,
    bundle: &Path,
    refspec: &str,
) -> Result<()> {
    let clone = sandbox.clone.display().to_string();
    send(
        runtime,
        sandbox,
        Sent {
            input: bundle,
            script: FETCH,
            args: &[&clone, refspec],
            root: false,
            deadline: BUNDLE_TIME,
            what: "The sandbox's fetch",
        },
    )
}

/// The branches of `heads` (`SHA<tab>refs/heads/NAME` lines) whose commits
/// `repo` lacks. A line that is no branch is an error: what it stood for is
/// not known.
pub(crate) fn unknown_heads(repo: &Path, heads: &str) -> Result<Vec<String>> {
    let mut left = Vec::new();
    for line in heads.lines() {
        let branch = line.split_once('\t').and_then(|(sha, name)| {
            let name = name.strip_prefix("refs/heads/")?;
            let sha = matches!(sha.len(), 40 | 64).then_some(sha)?;
            (sha.bytes().all(|b| b.is_ascii_hexdigit()) && !name.contains(char::is_control))
                .then_some((sha, name))
        });
        let Some((sha, name)) = branch else {
            bail!("The sandbox's list of its branches cannot be read");
        };
        let mut known = owner_git(repo);
        known.args(["cat-file", "-e", &format!("{sha}^{{commit}}")]);
        if !known.output().is_ok_and(|output| output.status.success()) {
            left.push(name.to_owned());
        }
    }
    Ok(left)
}

/// Git in the owner's repository: trusted, never in a clone.
pub(crate) fn owner_git(repo: &Path) -> Command {
    let mut command = vendetta_instance::command("git");
    command
        .arg("-C")
        .arg(repo)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_CONFIG_PARAMETERS");
    command
}

#[cfg(test)]
mod tests;
