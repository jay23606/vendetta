//! Skills in a fetched folder: the folder itself when it holds `SKILL.md`,
//! else each folder below it that does. A name and description come from the
//! `SKILL.md` frontmatter.
use anyhow::{Result, ensure};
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

/// The skills in `folder`.
pub fn find(folder: &Path) -> Result<Vec<Found>> {
    let mut found = Vec::new();
    walk(folder, 0, &mut found)?;
    found.sort_by(|a, b| a.name.cmp(&b.name));
    let mut names: Vec<&str> = found.iter().map(|skill| skill.name.as_str()).collect();
    names.dedup();
    ensure!(names.len() == found.len(), "Two skills here share a name");
    ensure!(!found.is_empty(), "No SKILL.md in {}", folder.display());
    Ok(found)
}

fn walk(folder: &Path, depth: usize, found: &mut Vec<Found>) -> Result<()> {
    let skill = folder.join("SKILL.md");
    if skill.is_file() {
        let text = std::fs::read_to_string(&skill).unwrap_or_default();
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
        let found = find(dir.path()).unwrap();
        assert_eq!(
            found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["a", "inner"]
        );
        assert!(find(&dir.path().join("a")).unwrap().len() == 1);
        assert!(find(&dir.path().join("b")).unwrap().len() == 1);
        std::fs::create_dir_all(dir.path().join("Bad Name")).unwrap();
        std::fs::write(dir.path().join("Bad Name/SKILL.md"), "x").unwrap();
        assert!(find(dir.path()).is_err());
    }
}
