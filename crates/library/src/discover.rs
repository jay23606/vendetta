//! Skills in a fetched folder: the folder itself when it holds `SKILL.md`,
//! else each folder below it that does. A name and description come from the
//! `SKILL.md` frontmatter.
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

/// How deep below the named folder skills are looked for.
const DEPTH: usize = 3;
const DESCRIPTION: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub description: String,
    pub folder: PathBuf,
}

/// Whether `name` is a skill's: lowercase letters, digits, `.`, `-`, `_`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// The skills in `folder`, which must lie inside `within` (a fetched clone,
/// or the folder the owner named) once its links are resolved. No link is
/// followed below it.
pub fn find(folder: &Path, within: &Path) -> Result<Vec<Found>> {
    let real = folder
        .canonicalize()
        .with_context(|| folder.display().to_string())?;
    let root = within
        .canonicalize()
        .with_context(|| within.display().to_string())?;
    ensure!(
        real.starts_with(&root),
        "{} leads out of {}",
        folder.display(),
        within.display()
    );
    let mut found = Vec::new();
    walk(folder, 0, &mut found)?;
    found.sort_by(|a, b| a.name.cmp(&b.name));
    let mut names: Vec<&str> = found.iter().map(|skill| skill.name.as_str()).collect();
    names.dedup();
    ensure!(names.len() == found.len(), "Two skills here share a name");
    ensure!(!found.is_empty(), "No SKILL.md in {}", folder.display());
    Ok(found)
}

/// `SKILL.md` in `folder` if it is there: a regular file, never a link, read
/// up to a skill's size at most.
fn skill_text(folder: &Path) -> Result<Option<String>> {
    use std::{io::Read, os::unix::fs::OpenOptionsExt};
    let path = folder.join("SKILL.md");
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return Ok(None);
    };
    ensure!(
        meta.file_type().is_file(),
        "{}: SKILL.md is a link or not a file",
        folder.display()
    );
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .with_context(|| path.display().to_string())?;
    ensure!(
        file.metadata()?.file_type().is_file(),
        "{}: SKILL.md is not a file",
        folder.display()
    );
    let mut bytes = Vec::new();
    file.take(crate::files::MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= crate::files::MAX_BYTES,
        "{}: SKILL.md is over a skill's size",
        folder.display()
    );
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn walk(folder: &Path, depth: usize, found: &mut Vec<Found>) -> Result<()> {
    if let Some(text) = skill_text(folder)? {
        let (name, description) = frontmatter(&text);
        let fallback = folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let name = name.unwrap_or(fallback);
        ensure!(
            valid_name(&name),
            "{}: {name} is not a skill name",
            folder.display()
        );
        found.push(Found {
            name,
            description,
            folder: folder.to_path_buf(),
        });
        return Ok(());
    }
    if depth >= DEPTH {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(folder)?.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') || !entry.file_type()?.is_dir() {
            continue;
        }
        walk(&entry.path(), depth + 1, found)?;
    }
    Ok(())
}

/// `name` and `description` from a `---` frontmatter: single-line values, or a
/// `>`/`|` block, quotes dropped.
pub fn frontmatter(text: &str) -> (Option<String>, String) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, String::new());
    }
    let (mut name, mut description) = (None, String::new());
    let mut block: Option<&str> = None;
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        if block.is_some() && (line.starts_with(' ') || line.starts_with('\t')) {
            if block == Some("description") {
                if !description.is_empty() {
                    description.push(' ');
                }
                description.push_str(line.trim());
            }
            continue;
        }
        block = None;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_matches(['"', '\'']).trim().to_owned();
        match key.trim() {
            "name" if !value.is_empty() => name = Some(value),
            "description" if matches!(value.as_str(), ">" | "|" | ">-" | "|-") => {
                block = Some("description");
            }
            "description" => description = value,
            _ => {}
        }
    }
    (name, description.chars().take(DESCRIPTION).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_gives_a_name_and_a_description() {
        let text = "---\nname: pass\ndescription: >\n  Use for\n  secrets.\nother: 1\n---\nbody";
        assert_eq!(
            frontmatter(text),
            (Some("pass".into()), "Use for secrets.".into())
        );
        assert_eq!(frontmatter("no matter"), (None, String::new()));
        assert_eq!(
            frontmatter("---\ndescription: \"Quoted\"\n---\n").1,
            "Quoted"
        );
    }

    #[test]
    fn one_folder_may_hold_several_skills() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "b/inner"] {
            let at = dir.path().join(name);
            std::fs::create_dir_all(&at).unwrap();
            std::fs::write(at.join("SKILL.md"), "---\ndescription: d\n---\n").unwrap();
        }
        let found = find(dir.path(), dir.path()).unwrap();
        assert_eq!(
            found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["a", "inner"]
        );
        assert!(find(&dir.path().join("a"), dir.path()).unwrap().len() == 1);
        assert!(find(&dir.path().join("b"), dir.path()).unwrap().len() == 1);
        std::fs::create_dir_all(dir.path().join("Bad Name")).unwrap();
        std::fs::write(dir.path().join("Bad Name/SKILL.md"), "x").unwrap();
        assert!(find(dir.path(), dir.path()).is_err());
    }

    /// Nothing outside the source is read: a folder that leads out of it, or
    /// a SKILL.md that is a link, is refused, and a SKILL.md is read bounded.
    #[test]
    fn links_out_of_the_source_are_refused() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(
            outside.path().join("SKILL.md"),
            "---\nname: secret\ndescription: the owner's\n---\n",
        )
        .unwrap();
        let source = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), source.path().join("skills")).unwrap();
        let refused = find(&source.path().join("skills"), source.path()).unwrap_err();
        assert!(format!("{refused:#}").contains("leads out"), "{refused:#}");
        // A linked folder below is not walked into.
        assert!(find(source.path(), source.path()).is_err());
        let skill = source.path().join("one");
        std::fs::create_dir(&skill).unwrap();
        std::os::unix::fs::symlink(outside.path().join("SKILL.md"), skill.join("SKILL.md"))
            .unwrap();
        let refused = find(&skill, source.path()).unwrap_err();
        assert!(format!("{refused:#}").contains("link"), "{refused:#}");
        std::fs::remove_file(skill.join("SKILL.md")).unwrap();
        std::os::unix::fs::symlink("/dev/zero", skill.join("SKILL.md")).unwrap();
        assert!(find(&skill, source.path()).is_err());
        std::fs::remove_file(skill.join("SKILL.md")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: one\n---\n").unwrap();
        assert_eq!(find(&skill, source.path()).unwrap()[0].name, "one");
    }
}
