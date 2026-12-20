//! A skill's files, read whole, and the content hash that names its copy.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// A skill at most this large, in bytes and files, enters the library.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_FILES: usize = 4000;
/// Modes a file takes in the library: plain or executable.
pub const PLAIN: u32 = 0o644;
pub const EXEC: u32 = 0o755;

/// One file of a skill: a path inside it, whether it runs, and its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    pub mode: u32,
    #[serde(with = "bytes_b64", default)]
    pub bytes: Vec<u8>,
}

mod bytes_b64 {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

impl File {
    pub fn sha256(&self) -> String {
        hex(&Sha256::digest(&self.bytes))
    }

    pub fn executable(&self) -> bool {
        self.mode & 0o111 != 0
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The content hash of `files`, `sha256:HEX`: over the files sorted by path,
/// each as `path NUL mode NUL length NUL bytes`.
pub fn hash(files: &[File]) -> String {
    let mut sorted: Vec<&File> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut digest = Sha256::new();
    for file in sorted {
        digest.update(file.path.as_bytes());
        digest.update([0]);
        digest.update(file.mode.to_string().as_bytes());
        digest.update([0]);
        digest.update(file.bytes.len().to_string().as_bytes());
        digest.update([0]);
        digest.update(&file.bytes);
    }
    format!("sha256:{}", hex(&digest.finalize()))
}

/// The hash without its `sha256:` prefix: a folder's name.
pub fn bare(hash: &str) -> Result<&str> {
    let hex = hash
        .strip_prefix("sha256:")
        .with_context(|| format!("{hash}: not a sha256 hash"))?;
    ensure!(
        hex.len() == 64
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "{hash}: not a sha256 hash"
    );
    Ok(hex)
}

pub fn total(files: &[File]) -> u64 {
    files.iter().map(|file| file.bytes.len() as u64).sum()
}

/// Whether `files` are within the limits and every path stays inside the skill.
pub fn check(files: &[File]) -> Result<()> {
    ensure!(!files.is_empty(), "A skill has no files");
    ensure!(
        files.len() <= MAX_FILES,
        "A skill has at most {MAX_FILES} files"
    );
    ensure!(
        total(files) <= MAX_BYTES,
        "A skill is at most {} MiB",
        MAX_BYTES / (1024 * 1024)
    );
    let mut seen = std::collections::BTreeSet::new();
    for file in files {
        ensure!(
            vendetta_base::source::inside(&file.path),
            "{}: a path inside the skill",
            file.path
        );
        ensure!(
            file.mode == PLAIN || file.mode == EXEC,
            "{}: mode {:o} is neither plain nor executable",
            file.path,
            file.mode
        );
        ensure!(seen.insert(file.path.as_str()), "{} twice", file.path);
    }
    ensure!(
        files.iter().any(|file| file.path == "SKILL.md"),
        "A skill has a SKILL.md"
    );
    Ok(())
}

/// Reads the skill folder `folder`: its regular files, `.git` left out. A
/// link, or anything over the limits, refuses the skill.
pub fn read_folder(folder: &Path) -> Result<Vec<File>> {
    let mut files = Vec::new();
    let mut bytes = 0u64;
    read_into(folder, folder, &mut files, &mut bytes)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    check(&files)?;
    Ok(files)
}

fn read_into(root: &Path, folder: &Path, files: &mut Vec<File>, bytes: &mut u64) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .with_context(|| folder.display().to_string())?
        .collect::<std::io::Result<_>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let kind = entry.file_type()?;
        let relative = path.strip_prefix(root)?.to_string_lossy().into_owned();
        if kind.is_symlink() {
            bail!("{relative} is a link: a skill holds files only");
        }
        if kind.is_dir() {
            read_into(root, &path, files, bytes)?;
        } else if kind.is_file() {
            let meta = entry.metadata()?;
            *bytes += meta.len();
            ensure!(
                *bytes <= MAX_BYTES && files.len() < MAX_FILES,
                "A skill is at most {} MiB and {MAX_FILES} files",
                MAX_BYTES / (1024 * 1024)
            );
            let executable = meta.permissions().mode() & 0o111 != 0;
            files.push(File {
                path: relative,
                mode: if executable { EXEC } else { PLAIN },
                bytes: std::fs::read(&path).with_context(|| path.display().to_string())?,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, mode: u32, text: &str) -> File {
        File {
            path: path.into(),
            mode,
            bytes: text.as_bytes().to_vec(),
        }
    }

    #[test]
    fn the_hash_ignores_order_and_tells_content_and_mode() {
        let a = file("SKILL.md", PLAIN, "one");
        let b = file("bin/run", EXEC, "two");
        assert_eq!(hash(&[a.clone(), b.clone()]), hash(&[b.clone(), a.clone()]));
        let mut plain = b.clone();
        plain.mode = PLAIN;
        assert_ne!(hash(&[a.clone(), b]), hash(&[a.clone(), plain]));
        assert_ne!(
            hash(std::slice::from_ref(&a)),
            hash(&[file("SKILL.md", PLAIN, "uno")])
        );
        assert!(bare(&hash(&[a])).is_ok());
        assert!(bare("sha256:../x").is_err());
    }

    #[test]
    fn a_folder_is_read_with_modes_and_refused_with_a_link_or_a_bad_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git/config"), "x").unwrap();
        std::fs::write(dir.path().join("SKILL.md"), "hi").unwrap();
        std::fs::write(dir.path().join("bin/run"), "#!/bin/sh").unwrap();
        std::fs::set_permissions(
            dir.path().join("bin/run"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        let files = read_folder(dir.path()).unwrap();
        assert_eq!(
            files
                .iter()
                .map(|f| (f.path.as_str(), f.mode))
                .collect::<Vec<_>>(),
            [("SKILL.md", PLAIN), ("bin/run", EXEC)]
        );
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join("link")).unwrap();
        assert!(
            read_folder(dir.path())
                .unwrap_err()
                .to_string()
                .contains("link")
        );
        assert!(check(&[file("../x", PLAIN, ""), file("SKILL.md", PLAIN, "")]).is_err());
        assert!(check(&[file("a", PLAIN, "")]).is_err());
    }
}
