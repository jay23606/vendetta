//! Chats: the project Vendetta makes and keeps itself. The Master lives in it,
//! and so does every agent started without a project of its own, each in a
//! folder Vendetta makes under its data directory.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// Vendetta's per-user data root: `$XDG_DATA_HOME/vendetta`, else
/// `$HOME/.local/share/vendetta`.
pub fn data_directory() -> PathBuf {
    data_root(
        crate::dirs::var_os("XDG_DATA_HOME"),
        crate::dirs::var_os("HOME"),
    )
}

fn data_root(data: Option<OsString>, home: Option<OsString>) -> PathBuf {
    data.map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| PathBuf::from(home.unwrap_or_default()).join(".local/share"))
        .join("vendetta")
}

/// The Master's own folder, in Chats.
pub fn master_directory() -> PathBuf {
    data_directory().join("master")
}

/// Where each chat's folder is made: `chats/YYYY-MM-DD-ID`.
pub fn chats_directory() -> PathBuf {
    data_directory().join("chats")
}

/// Whether `cwd` is the Master's folder.
pub fn is_master_directory(cwd: &str) -> bool {
    same(Path::new(cwd), &master_directory())
}

/// Whether `cwd` belongs to Chats: the Master's folder, or one in `chats/`.
pub fn in_chats(cwd: &str) -> bool {
    let path = Path::new(cwd);
    path.is_absolute()
        && (same(path, &master_directory())
            || path
                .strip_prefix(chats_directory())
                .is_ok_and(|rest| rest.components().next().is_some()))
}

fn same(path: &Path, other: &Path) -> bool {
    path == other || path.components().eq(other.components())
}

/// The logical project of a directory: Chats for the Master's folder and a
/// chat's, else its git root's name, else its own.
pub fn project(cwd: &str) -> String {
    if in_chats(cwd) {
        return vendetta_protocol::CHATS.to_owned();
    }
    let path = Path::new(cwd);
    if !path.exists() {
        // A removed folder is named for itself: walking up would reach
        // whatever repository holds its parents. Linux names a process's
        // removed working folder with " (deleted)" after.
        let path = Path::new(cwd.strip_suffix(" (deleted)").unwrap_or(cwd));
        return path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
    }
    path.ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_folder_is_named_for_itself_not_a_repository_above() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("holder/.git")).unwrap();
        std::fs::create_dir_all(temp.path().join("holder/tree/src")).unwrap();
        let src = temp.path().join("holder/tree/src");
        assert_eq!(project(src.to_str().unwrap()), "holder");
        let removed = temp.path().join("holder/trees/gone");
        assert_eq!(project(&format!("{} (deleted)", removed.display())), "gone");
        assert_eq!(project(removed.to_str().unwrap()), "gone");
    }

    #[test]
    fn the_data_root_follows_xdg_and_falls_back_to_home() {
        assert_eq!(
            data_root(Some("/x/data".into()), Some("/home/u".into())),
            Path::new("/x/data/vendetta")
        );
        assert_eq!(
            data_root(None, Some("/home/u".into())),
            Path::new("/home/u/.local/share/vendetta")
        );
        // A relative XDG value is ignored, as the spec says.
        assert_eq!(
            data_root(Some("rel".into()), Some("/home/u".into())),
            Path::new("/home/u/.local/share/vendetta")
        );
    }

    #[test]
    fn chats_holds_the_master_folder_and_each_chat_folder_only() {
        let chats = chats_directory();
        let one = chats.join("2026-11-25-k3f9");
        assert!(in_chats(one.to_str().unwrap()));
        assert!(in_chats(one.join("sub").to_str().unwrap()));
        assert!(!in_chats(chats.to_str().unwrap()));
        assert!(in_chats(master_directory().to_str().unwrap()));
        assert!(is_master_directory(&format!(
            "{}/",
            master_directory().display()
        )));
        assert!(!in_chats("/home/u/projects/web"));
        assert!(!in_chats("relative/chats"));
    }
}
