//! Persistent non-sensitive metadata for `telegram-group`.
//!
//! Stores only `last_update_id` and UI-created bindings in
//! `$XDG_STATE_HOME/vendetta/telegram-group/state.json` (`0700` dir, `0600` file),
//! writing to disk only when the serialized state actually changes.
//! Never persists prompt text, transcripts, or credentials.

use crate::{PLUGIN, config::GroupBinding, config::validate_binding};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};
use vendetta_protocol::{
    Atomic, load_state, private_state_directory, state_directory, write_atomic,
};

const STATE_FILE: &str = "state.json";
const MAX_STATE_BYTES: u64 = 1024 * 1024;

/// A group binding created from the Vendetta UI.
pub type UiBinding = GroupBinding;

/// Non-sensitive metadata for an in-flight group turn persisted across restarts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTurn {
    pub chat_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_message_id: Option<i64>,
    #[serde(default)]
    pub seen_busy: bool,
    #[serde(default)]
    pub replied: bool,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_since_ms: Option<u64>,
}

/// Non-sensitive persistent metadata stored on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_update_id: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ui_bindings: Vec<UiBinding>,
    /// Transcript cursor per conversation key for active turns only.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub turn_cursors: BTreeMap<String, String>,
    /// In-flight group turns awaiting reply delivery across restarts.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub active_turns: BTreeMap<String, PersistedTurn>,
}

/// Manages private state persistence in `$XDG_STATE_HOME/vendetta/telegram-group/state.json`.
pub struct StateStore {
    dir: PathBuf,
    pub data: PersistedState,
    last_written: Option<Vec<u8>>,
}

impl StateStore {
    /// Opens the default state store under `$XDG_STATE_HOME/vendetta/telegram-group`.
    pub fn open_default() -> Result<Self> {
        Self::open_in(state_directory().join(PLUGIN))
    }

    /// Opens a state store in `dir`, creating it with `0700` permissions if needed.
    pub fn open_in(dir: PathBuf) -> Result<Self> {
        private_state_directory(&dir)?;
        let data: PersistedState = load_state(
            &dir,
            STATE_FILE,
            MAX_STATE_BYTES,
            "telegram-group state file is too large",
            "telegram-group state file is invalid JSON",
        )?;
        validate_state(&data)?;
        let path = dir.join(STATE_FILE);
        let last_written = if path.exists() {
            Some(serialize_state(&data)?)
        } else {
            None
        };
        Ok(Self {
            dir,
            data,
            last_written,
        })
    }

    /// Returns the private, expiring media directory beside `state.json`.
    pub fn media_dir(&self) -> PathBuf {
        vendetta_protocol::media_folder(&self.dir.join(STATE_FILE))
    }

    /// Advances `last_update_id` monotonically and persists if changed.
    pub fn set_last_update_id(&mut self, update_id: i64) -> Result<()> {
        ensure!(update_id >= 0, "Telegram update_id must be non-negative");
        if self
            .data
            .last_update_id
            .is_some_and(|prev| prev >= update_id)
        {
            return Ok(());
        }
        self.data.last_update_id = Some(update_id);
        self.save_if_changed()
    }

    /// Persists `state.json` atomically (`0600`) only when its serialized bytes changed.
    pub fn save_if_changed(&mut self) -> Result<()> {
        validate_state(&self.data)?;
        let bytes = serialize_state(&self.data)?;
        if self.last_written.as_deref() == Some(bytes.as_slice()) {
            return Ok(());
        }
        private_state_directory(&self.dir)?;
        let destination = self.dir.join(STATE_FILE);
        let temporary = self.dir.join("state.json.tmp");
        write_atomic(&temporary, &destination, &bytes, Atomic::PRIVATE)
            .with_context(|| format!("Write {}", destination.display()))?;
        self.last_written = Some(bytes);
        Ok(())
    }
}

fn serialize_state(data: &PersistedState) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(data)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn validate_state(data: &PersistedState) -> Result<()> {
    if let Some(id) = data.last_update_id {
        ensure!(id >= 0, "Persisted last_update_id must be non-negative");
    }
    let mut seen_chats = HashSet::with_capacity(data.ui_bindings.len());
    let mut seen_ids = HashSet::with_capacity(data.ui_bindings.len());
    for binding in &data.ui_bindings {
        validate_binding(binding)?;
        ensure!(
            seen_chats.insert(binding.chat_id),
            "Duplicate UI binding for chat_id {}",
            binding.chat_id
        );
        if let Some(id) = binding
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ensure!(seen_ids.insert(id), "Duplicate UI binding for id {id}");
        }
    }
    for (key, turn) in &data.active_turns {
        ensure!(
            !key.is_empty() && key.len() <= 512,
            "Invalid active turn key"
        );
        ensure!(
            turn.chat_id < 0,
            "Invalid active turn chat_id {}",
            turn.chat_id
        );
    }
    for (key, cursor) in &data.turn_cursors {
        ensure!(
            !key.is_empty() && key.len() <= 512,
            "Invalid turn cursor key"
        );
        ensure!(
            cursor.len() <= vendetta_protocol::MAX_CURSOR_BYTES,
            "Invalid turn cursor length"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn sample_binding(chat_id: i64) -> UiBinding {
        UiBinding {
            chat_id,
            project: Some("vendetta".into()),
            title: Some("^worker$".into()),
            id: None,
            allowed_user_ids: vec![42],
            auto_resume: true,
            label: Some("group".into()),
        }
    }

    #[test]
    fn creates_private_dir_and_file_and_skips_unchanged_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("telegram-group");
        let mut store = StateStore::open_in(dir.clone()).unwrap();
        let dir_mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);

        // No file yet until something changes and saves.
        store.save_if_changed().unwrap();
        let path = dir.join(STATE_FILE);
        assert!(path.exists());
        let file_meta_1 = std::fs::metadata(&path).unwrap();
        assert_eq!(file_meta_1.permissions().mode() & 0o777, 0o600);

        // Calling save_if_changed again without modification must not rewrite (same inode & mtime).
        store.save_if_changed().unwrap();
        let file_meta_2 = std::fs::metadata(&path).unwrap();
        assert_eq!(file_meta_1.ino(), file_meta_2.ino());
        assert_eq!(file_meta_1.mtime_nsec(), file_meta_2.mtime_nsec());

        // Mutating writes the updated contents.
        store.set_last_update_id(10).unwrap();
        store.data.ui_bindings.push(sample_binding(-100123));
        store.save_if_changed().unwrap();
        let file_meta_3 = std::fs::metadata(&path).unwrap();
        assert!(file_meta_3.len() > file_meta_2.len());

        // Reload round-trip.
        let reloaded = StateStore::open_in(dir).unwrap();
        assert_eq!(reloaded.data.last_update_id, Some(10));
        assert_eq!(reloaded.data.ui_bindings, vec![sample_binding(-100123)]);
    }

    #[test]
    fn monotonic_update_id_and_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = StateStore::open_in(tmp.path().join("state")).unwrap();
        store.set_last_update_id(50).unwrap();
        store.set_last_update_id(40).unwrap();
        assert_eq!(store.data.last_update_id, Some(50));
        assert!(store.set_last_update_id(-1).is_err());
    }
}
