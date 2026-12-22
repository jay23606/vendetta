//! What a sandbox's clone holds and the owner's repository does not: what
//! `status` lists, and what deleting the clone would lose. What could not be
//! read is said so, never "none".

use super::super::{
    Sandbox,
    clone::{self, At, Loose, held, owner_git as git, unknown_heads},
    container::{plural, run as checked},
    provisioner::{Container, Status},
};
use super::{Sandboxes, lifecycle::owns_volume};
use anyhow::{Result, anyhow, bail, ensure};
use std::path::Path;

/// What the clone holds, all of it or its branches alone: read in the sandbox
/// while it runs, else in a throwaway run on the clone, of its container's
/// image or, with no container, of the one there. `None` when no clone was
/// ever finished.
pub(super) fn clone_holds(
    context: &Sandboxes,
    sandbox: &Sandbox,
    container: Option<&Container>,
    all: bool,
) -> Result<Option<clone::Holds>> {
    let runtime = context.on(sandbox)?;
    if container.is_some_and(|container| container.status == Status::Running) {
        return clone::read(&runtime, sandbox, At::Running, all);
    }
    // A run on a volume that is not there would make it.
    let there = if sandbox.mounts() {
        sandbox.clone.try_exists()?
    } else {
        owns_volume(context, sandbox, &sandbox.clone_volume)?
    };
    if !there {
        return Ok(None);
    }
    let image = match container {
        Some(container) => container.image.clone(),
        None => {
            let built = context.images_for(sandbox)?.built()?;
            let tag = built.map(|built| built.tag).unwrap_or_default();
            ensure!(
                !tag.is_empty() && runtime.image_id(&tag)?.is_some(),
                "it has no container, and no sandbox image is there to read its clone with"
            );
            tag
        }
    };
    clone::read(&runtime, sandbox, At::Image(&image), all)
}

/// Branches in a mounted clone whose commits the owner's repo does not have.
pub(crate) fn unfetched_here(sandbox: &Sandbox) -> Result<Vec<String>> {
    if !sandbox.clone.try_exists()? {
        return Ok(Vec::new());
    }
    let clone = format!("file://{}", sandbox.clone.display());
    let mut remote = git(&sandbox.repo);
    remote.args([
        "-c",
        "protocol.file.allow=always",
        "ls-remote",
        "--heads",
        &clone,
    ]);
    let heads = checked(remote, "Listing the sandbox's branches")?;
    unknown_heads(&sandbox.repo, &heads)
}

/// The clone's branches whose commits the owner's repo lacks, wherever the
/// clone is.
pub(super) fn unfetched(
    context: &Sandboxes,
    sandbox: &Sandbox,
    container: Option<&Container>,
) -> Result<Vec<String>> {
    if sandbox.mounts() {
        return unfetched_here(sandbox);
    }
    match clone_holds(context, sandbox, container, false)? {
        Some(holds) => unknown_heads(&sandbox.repo, &holds.heads),
        None => Ok(Vec::new()),
    }
}

/// What deleting the clone would lose.
pub(crate) struct Left {
    /// Its branches not fetched.
    pub branches: Result<Vec<String>>,
    /// What no fetch brings.
    pub loose: Result<Loose>,
}

/// [`Left`] of `sandbox`, whose container is `container`.
pub(crate) fn left(context: &Sandboxes, sandbox: &Sandbox, container: Option<&Container>) -> Left {
    let holds = clone_holds(context, sandbox, container, true).map(Option::unwrap_or_default);
    // This host's git reads the branches of a clone here, whatever runs it.
    let branches = match &holds {
        _ if sandbox.mounts() => unfetched_here(sandbox),
        Ok(holds) => unknown_heads(&sandbox.repo, &holds.heads),
        Err(error) => Err(anyhow!("{error:#}")),
    };
    Left {
        branches,
        loose: holds.map(|holds| in_none(&sandbox.repo, holds.loose)),
    }
}

/// `loose`, less the commits `repo` has.
fn in_none(repo: &Path, mut loose: Loose) -> Loose {
    loose
        .commits
        .retain(|commit, _| !held(repo, commit, &[], &[]));
    loose
}

/// `a`, `a and b`, `a, b, and c`.
pub(crate) fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

impl Left {
    /// The same, read once it was stopped, `before` while it ran: a worktree
    /// outside the clone, which only the running sandbox could read, is as it
    /// was then.
    pub(super) fn since(mut self, before: &Self) -> Self {
        if let (Ok(now), Ok(before)) = (&mut self.loose, &before.loose) {
            for folder in std::mem::take(&mut now.unseen) {
                match before.changes.get(&folder) {
                    Some(count) => {
                        now.changes.insert(folder, *count);
                    }
                    None => now.unseen.push(folder),
                }
            }
        }
        self
    }

    /// What it holds, in words, one or more than one of it; `None` when
    /// nothing was found.
    pub(crate) fn said(&self) -> Option<(String, bool)> {
        let (mut parts, mut total) = (Vec::new(), 0);
        let mut add = |count: usize, one: &str, many: &str, more: &str| {
            if count > 0 {
                parts.push(format!("{}{more}", plural(count, one, many)));
                total += count;
            }
        };
        if let Ok(loose) = &self.loose {
            let changes: usize = loose.changes.values().sum();
            add(changes, "change", "changes", " not committed");
            add(loose.stashes, "stash", "stashes", "");
            let commits: usize = loose.commits.values().sum();
            add(commits, "commit", "commits", " on no branch");
        }
        if let Ok(branches) = &self.branches {
            let named = format!(" not fetched ({})", branches.join(", "));
            add(branches.len(), "branch", "branches", &named);
        }
        (!parts.is_empty()).then(|| (listed(&parts), total > 1))
    }

    /// What could not be read, and why; `None` when all of it was.
    pub(crate) fn unread(&self) -> Option<(String, String)> {
        let what = match (&self.branches, &self.loose) {
            (Ok(_), Ok(loose)) if loose.unseen.is_empty() => return None,
            (Ok(_), Ok(loose)) => {
                return Some((
                    format!("changes in {}", listed(&loose.unseen)),
                    "only the running sandbox reads a worktree outside its clone: start it first"
                        .into(),
                ));
            }
            (Err(_), Ok(_)) => "branches",
            (Ok(_), Err(_)) => "uncommitted changes",
            (Err(_), Err(_)) => "branches and uncommitted changes",
        };
        let error = self.branches.as_ref().err().or(self.loose.as_ref().err());
        Some((
            what.to_owned(),
            error.map(|error| format!("{error:#}")).unwrap_or_default(),
        ))
    }

    /// Refuses while anything would be lost, or could not be read.
    pub(super) fn nothing(&self, name: &str) -> Result<()> {
        if let Some((what, error)) = self.unread() {
            bail!(
                "Its {what} could not be read, so they count as work that would be lost \
                 ({error}): pass --force to delete them unread"
            );
        }
        let Some((what, _)) = self.said() else {
            return Ok(());
        };
        if self.branches.as_ref().is_ok_and(|left| !left.is_empty()) {
            bail!(
                "{name} holds {what}, nowhere else. Run vendetta sandbox fetch {name} for its \
                 branches, or pass --force to lose it all"
            );
        }
        bail!(
            "{name} holds {what}, nowhere else. Commit it to a branch and fetch that, or pass \
             --force to lose it"
        );
    }
}
