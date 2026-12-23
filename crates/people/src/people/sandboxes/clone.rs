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
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use vendetta_provision::{Bind, Volume};

/// How long reading the clone may take: a stopped VM's boots a VM first.
const READ_TIME: Duration = Duration::from_secs(60);

/// Whether the clone is there, as each start asks: only `made` says so, and
/// anything else leaves it to [`MAKE`], which looks for itself.
const LOOK: &str = r#"PATH=/usr/bin:/bin
cd "$1" 2>/dev/null && [ -e .git ] && ! [ -e .vendetta-clone.whole ] && echo made
exit 0"#;

/// Makes the clone in `$1`, its origin `$2`, from the bundle `$f`. One at a
/// time, by a lock on the folder that a run whose connection is gone holds
/// too, and a clone already there is left as it is. It is made whole aside,
/// its origin set, then moved in, `.git` last: a folder with a `.git` holds a
/// finished clone, and the sandbox's worker never sees one naming the bundle,
/// which it would file as a local project. A try cut off while cloning is made
/// again; one cut off while moving goes on. A file already in the way stays:
/// what is missing under it is written.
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
  [ "$n" != .git ] && ! [ -e "./$n" ] && ! [ -L "./$n" ] || continue
  [ -e "$e" ] || [ -L "$e" ] || continue
  mv -T -- "$e" "./$n" || exit 1
done
in_it() { git --git-dir="$t/.git" --work-tree=. "$@"; }
in_it ls-files -z --deleted | in_it checkout-index -z --stdin
left=$(in_it ls-files --deleted) && [ -z "$left" ] || exit 1
mv -T "$t/.git" .git && rm -rf "$t""#;

/// Set before [`READ`] in a sandbox: its own programs, and none of its user's
/// git settings, which a run on the clone alone does not have. A file only
/// those ignore counts as a change, whoever reads.
const INSIDE: &str = "export PATH=/usr/bin:/bin HOME=/dev/null XDG_CONFIG_HOME=/dev/null \
     GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.excludesFile GIT_CONFIG_VALUE_0=/dev/null\n";

/// Says what the folder `$1` holds: `none` when no clone was ever finished
/// there, else `clone` and its branches as `SHA<tab>REF`. With `$2`, also what
/// no fetch brings, one line for each: `commit SHA`, which no branch or remote
/// has, whatever tag, other ref or worktree's HEAD does; `unpushed SHA`, a
/// submodule's, which no remote has; `stash SHA`; `unfinished` for a rebase or
/// a merge; and `changes N FOLDER` for a worktree's or submodule's uncommitted
/// ones. A worktree outside the clone is there only in the sandbox itself, `$2`
/// then `running`: anywhere else it is `unseen FOLDER`. With `$2` as `folder`
/// it is a project's own, and `unpushed` says its branches' too, and those a
/// sandbox's fetch brought. `end` closes every answer, so one cut short is
/// never taken for a shorter one. Files that are not the clone's, with no
/// `.git` beside them, are nobody's to call nothing.
const READ: &str = r#"cd "$1" || exit 1
if ! [ -e .git ]; then
  t=.vendetta-clone.whole
  if [ -e "$t" ]; then
    there=$(git --git-dir="$t/.git" --work-tree=. --no-optional-locks status --porcelain) || exit 1
    other=$(printf "%s\n" "$there" | grep -vxE -e "" -e " D .*" -e "[?]{2} (lost[+]found|[.]vendetta-clone([.]whole)?)/")
  else
    there=$(ls -A) || exit 1
    other=$(printf "%s\n" "$there" | grep -vxF -e "" -e lost+found -e .vendetta-clone)
  fi
  [ -z "$other" ] || { echo "its folder holds files that are no clone's" >&2; exit 1; }
  echo none; echo end; exit 0
fi
echo clone
git for-each-ref --format="%(objectname)%09%(refname)" refs/heads/ || exit 1
[ -n "$2" ] || { echo end; exit 0; }
what=$2 here=$(pwd -P) root=$(git rev-parse --absolute-git-dir) || exit 1
commits() {
  kind=$1; shift
  git --git-dir=. rev-list --ignore-missing --no-commit-header --format="$kind %H" "$@"
}
# Those of the worktree $1, less the worktrees inside it, which are read as their own.
changes() {
  at=$1; set -- .
  trees=$(git -C "$at" worktree list --porcelain) || return 1
  while IFS= read -r tree; do
    case $tree in "worktree $at/"*) set -- "$@" ":(exclude,literal)${tree#"worktree $at/"}" ;; esac
  done <<LIST
$trees
LIST
  s=$(git -C "$at" --no-optional-locks status --porcelain --untracked-files=all --ignore-submodules=dirty -- "$@") || return 1
  printf "changes %s %s\n" "$(printf %s "$s" | grep -c "")" "$at"
}
# Each repository in the git folder $1, the submodules' it keeps too, and each worktree of theirs: all have a HEAD.
repositories() (
  heads=$(find "$1" -type f -name HEAD) || exit 1
  while IFS= read -r g; do
    case $g in "$1"/HEAD | "$1"/*/HEAD) g=${g%/HEAD} ;; *) exit 1 ;; esac
    cd "$g" || exit 1
    if [ -f gitdir ]; then
      t=$(cat gitdir) && t=${t%/.git} || exit 1
      # The folder itself is one: its repository stays.
      [ "$g" != "$root" ] || commits unpushed HEAD --not --branches --remotes || exit 1
    elif [ -d objects ] && [ -d refs ]; then
      if [ "$g" != "$root" ]; then
        # Its tags came with it, and so did a commit that was fetched by name.
        commits unpushed --exclude=refs/stash --all --not --remotes --tags $(cut -f1 FETCH_HEAD 2> /dev/null) || exit 1
      elif [ "$what" = folder ]; then
        commits unpushed --exclude="refs/[!h]*" --all --remotes=sandbox --remotes=sandbox-kept \
          --not --exclude="sandbox/*" --exclude="sandbox-kept/*" --remotes || exit 1
      else
        commits commit --exclude=refs/stash --exclude="refs/prefetch/*" --all --not --branches --remotes || exit 1
      fi
      ! git --git-dir=. rev-parse --quiet --verify refs/stash > /dev/null \
        || commits stash --walk-reflogs refs/stash || exit 1
      case $g in "$root") t=$here ;; */.git) t=.. ;; *) t=$(git --git-dir=. config core.worktree) ;; esac
    else continue
    fi
    for o in rebase-merge rebase-apply MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD sequencer; do
      [ ! -e "$o" ] || { echo unfinished; break; }
    done
    if [ -z "$t" ]; then continue
    elif [ -d "$t" ]; then
      t=$(cd "$t" && pwd -P) && changes "$t" || exit 1
      # A repository added as it was keeps its own git folder.
      git -C "$t" ls-files --stage | sed -n "s/^160000 [^	]*	//p" | while IFS= read -r p; do
        [ ! -d "$t/$p/.git" ] || repositories "$t/$p/.git" || exit 1
      done || exit 1
    elif [ "$what" != folder ]; then
      t=$(realpath -m -- "$t") || exit 1
      case $what$t in running* | "stopped$here"/*) printf "changes 0 %s\n" "$t" ;; *) printf "unseen %s\n" "$t" ;; esac
    fi
  done <<LIST
$heads
LIST
)
repositories "$root" || exit 1
echo end"#;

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
    /// In a throwaway run of this image on the clone alone, with no network.
    Image(&'a str),
}

/// What a finished clone holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Holds {
    /// Its branches, as `SHA<tab>refs/heads/NAME` lines.
    pub heads: String,
    /// What no fetch brings, when asked for.
    pub loose: Loose,
}

/// What a clone, or a project's folder, holds that no fetch of its branches
/// brings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Loose {
    /// Each worktree's uncommitted changes, by its folder.
    pub changes: BTreeMap<String, usize>,
    pub stashes: usize,
    /// How many of its worktrees are in a rebase or a merge.
    pub unfinished: usize,
    /// The commits no branch has.
    pub commits: Vec<String>,
    /// How many commits no remote has, where a branch does not help: a
    /// submodule's, and a folder's that goes.
    pub unpushed: usize,
    /// Worktrees outside the clone, which only the running sandbox can read.
    pub unseen: Vec<String>,
}

/// Whether the running sandbox has its clone, finished.
pub(crate) fn made(runtime: &Runtime, sandbox: &Sandbox) -> Result<bool> {
    let clone = sandbox.clone.display().to_string();
    let looked = ["/bin/sh", "-c", LOOK, "sh", &clone];
    let made = runtime.exec(&sandbox.container, None, &looked)?;
    Ok(made.checked("Looking for the clone")?.trim() == "made")
}

/// Makes the clone in the running sandbox, its origin `origin`, else the
/// owner's repository's path, as a local clone's. A clone there already is
/// left as it is.
pub(crate) fn make(runtime: &Runtime, sandbox: &Sandbox, origin: Option<&str>) -> Result<()> {
    let clone = sandbox.clone.display().to_string();
    let container = &sandbox.container;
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
    let bundle = bundle_file(&sandbox.directory, "clone");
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

/// What the clone holds, all of it or its branches alone; `None` when no clone
/// was ever finished there.
pub(crate) fn read(
    runtime: &Runtime,
    sandbox: &Sandbox,
    at: At<'_>,
    all: bool,
) -> Result<Option<Holds>> {
    let clone = sandbox.clone.display().to_string();
    let what = match (all, at) {
        (false, _) => "",
        (true, At::Running) => "running",
        (true, At::Image(_)) => "stopped",
    };
    let script = format!("{INSIDE}{READ}");
    let arguments = ["-c", &script, "sh", &clone, what];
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
            binds: sandbox
                .mounts()
                .then(|| Bind {
                    source: sandbox.clone.clone(),
                    path: sandbox.clone.clone(),
                    read_only: true,
                })
                .into_iter()
                .collect(),
            volumes: (!sandbox.mounts())
                .then(|| Volume {
                    volume: sandbox.clone_volume.clone(),
                    path: clone.clone(),
                })
                .into_iter()
                .collect(),
            network: false,
            deadline: READ_TIME,
        })?,
    };
    holds(&ran.checked("Reading the clone")?)
}

/// What only `folder` has, a project's own: read here, as a clone is, by the
/// owner's git and its settings. Nothing when it is gone.
pub(crate) fn read_folder(folder: &Path) -> Result<Loose> {
    if !folder.try_exists()? {
        return Ok(Loose::default());
    }
    let mut read = owners("/bin/sh");
    read.args(["-c", READ, "sh"]).arg(folder).arg("folder");
    let said = super::container::run(read, "Reading it")?;
    let mut loose = holds(&said)?.unwrap_or_default().loose;
    // A worktree outside it stays, with its changes.
    let real = std::fs::canonicalize(folder)?;
    let inside = |tree: &String, _: &mut usize| Path::new(tree).starts_with(&real);
    loose.changes.retain(inside);
    Ok(loose)
}

/// [`READ`]'s answer. One cut short, wherever that is, is an error.
fn holds(said: &str) -> Result<Option<Holds>> {
    let whole = said
        .strip_suffix("\nend\n")
        .context("The clone's answer was not whole")?;
    let mut lines = whole.lines();
    match (lines.next(), whole) {
        (_, "none") => return Ok(None),
        (Some("clone"), _) => {}
        _ => bail!("The clone's answer cannot be read"),
    }
    let mut holds = Holds::default();
    for line in lines {
        if line.contains('\t') {
            holds.heads.push_str(line);
            holds.heads.push('\n');
        } else {
            holds
                .loose
                .add(line)
                .context("The clone's answer cannot be read")?;
        }
    }
    Ok(Some(holds))
}

impl Loose {
    /// One line of [`READ`]'s; `None` when it is none of them.
    fn add(&mut self, line: &str) -> Option<()> {
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        match what {
            "commit" => self.commits.push(is_commit(rest)?.to_owned()),
            "unpushed" => self.unpushed += is_commit(rest).map(|_| 1)?,
            "stash" => self.stashes += is_commit(rest).map(|_| 1)?,
            "unfinished" if rest.is_empty() => self.unfinished += 1,
            // The owner reads these.
            _ if rest.contains(char::is_control) => return None,
            "changes" => {
                let (count, folder) = rest.split_once(' ')?;
                self.changes.insert(folder.to_owned(), count.parse().ok()?);
            }
            "unseen" => self.unseen.push(rest.to_owned()),
            _ => return None,
        }
        Some(())
    }
}

/// A commit's whole name.
fn is_commit(name: &str) -> Option<&str> {
    (matches!(name.len(), 40 | 64) && name.bytes().all(|b| b.is_ascii_hexdigit())).then_some(name)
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
    let sent = ended.last().parse();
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

/// The branches of `heads` (`SHA<tab>refs/heads/NAME` lines), each its commit
/// and name. A line that is no branch is an error: what it stood for is not
/// known.
pub(crate) fn branches(heads: &str) -> Result<Vec<(&str, &str)>> {
    heads
        .lines()
        .map(|line| {
            line.split_once('\t')
                .and_then(|(sha, name)| {
                    let name = name.strip_prefix("refs/heads/")?;
                    (!name.contains(char::is_control)).then_some((is_commit(sha)?, name))
                })
                .context("The sandbox's list of its branches cannot be read")
        })
        .collect()
}

/// The branches of `heads` whose commits `repo` lacks.
pub(crate) fn unknown_heads(repo: &Path, heads: &str) -> Result<Vec<String>> {
    Ok(branches(heads)?
        .into_iter()
        .filter(|(sha, _)| !held(repo, &[sha], &[], &[]))
        .map(|(_, name)| name.to_owned())
        .collect())
}

/// Whether `repo` keeps `commits`: one of its refs but `except`, or of the
/// commits `besides`, has each. An object there that none of them has goes
/// with git's next cleaning, a HEAD on it with the next checkout, and what git
/// cannot say is no.
pub(crate) fn held(repo: &Path, commits: &[&str], except: &[&str], besides: &[&str]) -> bool {
    let mut lacking = owner_git(repo);
    lacking.args(["rev-list", "--max-count=1"]);
    lacking.args(commits).arg("--not").args(besides);
    lacking
        .args(except.iter().map(|except| format!("--exclude={except}")))
        .arg("--glob=refs/*")
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.is_empty())
}

/// Where this process puts its bundle of `what` in `folder`. What processes
/// killed before they deleted theirs left goes: each is as large as the
/// branches, and git's lock on one would refuse the next.
pub(crate) fn bundle_file(folder: &Path, what: &str) -> PathBuf {
    let start = format!(".{what}-");
    let own = std::process::id();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name
            .to_str()
            .and_then(|name| name.strip_prefix(&start)?.split('.').next()?.parse().ok());
        if pid.is_some_and(|pid: u32| {
            pid == own || vendetta_protocol_rt::process::process_start(pid).is_empty()
        }) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    folder.join(format!("{start}{own}.bundle"))
}

/// Git in the owner's repository: trusted, never in a clone.
pub(crate) fn owner_git(repo: &Path) -> Command {
    let mut command = owners("git");
    command.arg("-C").arg(repo);
    command
}

/// A program of the owner's that git's own variables here say nothing to.
fn owners(program: &str) -> Command {
    let mut command = vendetta_instance::command(program);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_CONFIG_PARAMETERS");
    command
}

#[cfg(test)]
mod tests;
