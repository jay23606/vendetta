//! A skill source fetched and read, installing nothing: a repository folder
//! at a commit (`OWNER/REPO/FOLDER`, any git URL), or a folder of the
//! owner's read live. The files are scanned and the limits applied, so what
//! the owner reviews is what a later install keeps.
use crate::{
    File,
    discover::{self, Found},
    files,
    scan::{self, Flag},
};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use vendetta_base::install::fetch::{self, Staged};
use vendetta_base::source::Source;

/// One skill in a source, read whole.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub name: String,
    pub description: String,
    pub files: Vec<File>,
    pub hash: String,
    pub flags: Vec<Flag>,
    /// Where it was read: the folder to watch, for a live skill.
    pub folder: PathBuf,
}

/// A fetched source: the commit it was at, and the skills in it.
pub struct Fetched {
    /// As the owner gave it.
    pub text: String,
    pub git_ref: Option<String>,
    /// `None` for a folder read live.
    pub commit: Option<String>,
    pub skills: Vec<Candidate>,
    _staged: Option<Staged>,
}

fn candidates(found: Vec<Found>) -> Result<Vec<Candidate>> {
    found
        .into_iter()
        .map(|skill| {
            let files = files::read_folder(&skill.folder)
                .with_context(|| format!("The skill {}", skill.name))?;
            Ok(Candidate {
                hash: files::hash(&files),
                flags: scan::flags(&files),
                name: skill.name,
                description: skill.description,
                folder: skill.folder,
                files,
            })
        })
        .collect()
}

/// Fetches `text` (a source as `vendetta skill install` takes it) into
/// `staging`, its default branch or `git_ref`, and reads its skills.
pub fn fetch(text: &str, git_ref: Option<&str>, staging: &Path) -> Result<Fetched> {
    fetch::sweep(staging);
    std::fs::create_dir_all(staging)?;
    let source = Source::parse(text, git_ref)?;
    let staged = fetch::stage(&source, staging, true)?;
    let found = discover::find(&staged.folder(), &staged.dir)
        .with_context(|| format!("In {} at {}", source.text, staged.short_commit()))?;
    Ok(Fetched {
        text: source.text.clone(),
        git_ref: source.git_ref.clone(),
        commit: Some(staged.commit.clone()),
        skills: candidates(found)?,
        _staged: Some(staged),
    })
}

/// A folder of the owner's, named by its absolute path (or `~/…`), read
/// where it is.
/// Refuses a name twice among what one install or import takes, before
/// anything is written: the second would fail after the first was.
pub fn unique<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        ensure!(
            seen.insert(name),
            "{name} is there twice: take one (`--skill`, or import one folder)"
        );
    }
    Ok(())
}

pub fn read_live(text: &str) -> Result<Fetched> {
    let folder = expand(text)?;
    ensure!(
        folder.is_absolute() && folder.is_dir(),
        "A live skill is a folder, named by its absolute path"
    );
    Ok(Fetched {
        text: folder.display().to_string(),
        git_ref: None,
        commit: None,
        skills: candidates(discover::find(&folder, &folder)?)?,
        _staged: None,
    })
}

fn expand(text: &str) -> Result<PathBuf> {
    match text.strip_prefix("~/") {
        Some(rest) => Ok(PathBuf::from(
            vendetta_protocol::dirs::var_os("HOME").context("No HOME")?,
        )
        .join(rest)),
        None => Ok(PathBuf::from(text)),
    }
}

impl Fetched {
    /// Refused when the source is at another commit than the owner saw.
    pub fn at(&self, expected: &str) -> Result<()> {
        let commit = self.commit.as_deref().unwrap_or_default();
        ensure!(
            expected.len() >= 7 && commit.starts_with(expected),
            "changed: {} is at {} now, not the {expected} you saw: review it again",
            self.text,
            &commit[..commit.len().min(12)]
        );
        Ok(())
    }

    /// The skills named, or all when none are; a name it lacks refuses.
    pub fn pick(&self, names: &[String]) -> Result<Vec<&Candidate>> {
        if names.is_empty() {
            return Ok(self.skills.iter().collect());
        }
        names
            .iter()
            .map(|name| {
                self.skills
                    .iter()
                    .find(|skill| &skill.name == name)
                    .with_context(|| {
                        format!(
                            "{} has no skill {name}: it holds {}",
                            self.text,
                            self.skills
                                .iter()
                                .map(|skill| skill.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
            })
            .collect()
    }
}

/// A flagged file of `skill` the owner did not confirm refuses it.
pub fn confirmed(skill: &Candidate, confirm: &[(String, String)]) -> Result<()> {
    let open = scan::unconfirmed(&skill.flags, confirm);
    if let Some(flag) = open.first() {
        anyhow::bail!(
            "flagged: {}/{} {} (sha256 {}): confirm it by its path and digest",
            skill.name,
            flag.path,
            flag.reason,
            flag.sha256
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_taken_twice_is_refused_before_anything_is_written() {
        assert!(unique(["a", "b"].into_iter()).is_ok());
        let error = unique(["a", "b", "a"].into_iter()).unwrap_err();
        assert!(error.to_string().contains("a is there twice"), "{error}");
    }
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }

    fn repo(dir: &Path, text: &str) -> String {
        std::fs::create_dir_all(dir.join("skills/pass")).unwrap();
        std::fs::write(dir.join("skills/pass/SKILL.md"), text).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", "x"]);
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn a_repository_folder_is_read_at_its_commit_and_refused_once_it_moved() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin");
        let first = repo(&origin, "---\nname: pass\ndescription: d\n---\nv1");
        let text = format!("{}//skills", origin.display());
        let staging = dir.path().join("staging");
        let fetched = fetch(&text, None, &staging).unwrap();
        assert_eq!(fetched.commit.as_deref(), Some(first.as_str()));
        assert_eq!(fetched.skills.len(), 1);
        assert_eq!(fetched.skills[0].name, "pass");
        fetched.at(&first[..12]).unwrap();
        std::fs::write(
            origin.join("skills/pass/SKILL.md"),
            "---\nname: pass\n---\nv2",
        )
        .unwrap();
        git(&origin, &["commit", "-qam", "y"]);
        let moved = fetch(&text, None, &staging).unwrap();
        let error = moved.at(&first).unwrap_err().to_string();
        assert!(error.starts_with("changed:"), "{error}");
        assert!(moved.pick(&["nope".into()]).is_err());
        assert_eq!(moved.pick(&[]).unwrap().len(), 1);
    }

    #[test]
    fn a_flagged_file_installs_only_confirmed_by_path_and_digest() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("mine")).unwrap();
        std::fs::write(dir.path().join("mine/SKILL.md"), "---\nname: mine\n---\n").unwrap();
        std::fs::write(dir.path().join("mine/.env"), "A=1").unwrap();
        let live = read_live(&dir.path().join("mine").display().to_string()).unwrap();
        assert!(live.commit.is_none());
        let skill = &live.skills[0];
        assert_eq!(skill.flags.len(), 1);
        assert!(
            confirmed(skill, &[])
                .unwrap_err()
                .to_string()
                .starts_with("flagged:")
        );
        let sha = skill.flags[0].sha256.clone();
        confirmed(skill, &[(".env".into(), sha)]).unwrap();
        assert!(read_live("relative/dir").is_err());
    }
}
