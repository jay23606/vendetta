//! Skills read live: folders of the owner's on this worker, listed in
//! `tools/live.json` by the worker's `skill install --live`, each sent to the
//! library whenever its content changes. A change that adds a flagged file
//! nobody confirmed is held back, never sent.
use anyhow::Result;
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};
use vendetta_library::{File, files, scan};

#[derive(Debug, Deserialize)]
struct Entry {
    path: String,
    /// `[PATH, SHA256]` of flagged files the owner confirmed at install.
    #[serde(default)]
    confirmed: Vec<(String, String)>,
}

#[derive(Default)]
pub struct Watch {
    /// The hash last sent, or last refused, per skill.
    seen: BTreeMap<String, String>,
}

impl Watch {
    /// Sends each live folder whose files changed since last looked at.
    /// Errors are those of one skill; the others still go.
    pub fn tick(
        &mut self,
        live: &Path,
        send: &dyn Fn(&str, &[File]) -> Result<()>,
    ) -> Vec<(String, anyhow::Error)> {
        let entries: BTreeMap<String, Entry> = std::fs::read(live)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        self.seen.retain(|name, _| entries.contains_key(name));
        let mut failed = Vec::new();
        for (name, entry) in entries {
            let read = files::read_folder(Path::new(&entry.path));
            let outcome = read.and_then(|read| {
                let hash = files::hash(&read);
                if self.seen.get(&name) == Some(&hash) {
                    return Ok(());
                }
                let open = scan::unconfirmed(&scan::flags(&read), &entry.confirmed).len();
                anyhow::ensure!(
                    open == 0,
                    "{open} flagged file(s) not confirmed: `vendetta skill review` shows them"
                );
                send(&name, &read)?;
                // Only what went out is seen: an edit made while the
                // library is unreachable is sent again.
                self.seen.insert(name.clone(), hash);
                Ok(())
            });
            if let Err(error) = outcome {
                failed.push((name, error));
            }
        }
        failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_changed_folder_is_sent_once_and_an_unconfirmed_flag_is_held_back() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("mine");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), "---\nname: mine\n---\n").unwrap();
        let live = dir.path().join("live.json");
        std::fs::write(
            &live,
            serde_json::json!({"mine": {"path": folder}}).to_string(),
        )
        .unwrap();
        let sent = RefCell::new(Vec::new());
        let send = |name: &str, files: &[File]| {
            sent.borrow_mut().push((name.to_owned(), files.len()));
            Ok(())
        };
        let mut watch = Watch::default();
        assert!(watch.tick(&live, &send).is_empty());
        assert!(watch.tick(&live, &send).is_empty());
        assert_eq!(sent.borrow().len(), 1, "unchanged: not sent again");
        std::fs::write(folder.join("SKILL.md"), "---\nname: mine\n---\nmore").unwrap();
        watch.tick(&live, &send);
        assert_eq!(sent.borrow().len(), 2);
        std::fs::write(folder.join(".env"), "A=1").unwrap();
        let failed = watch.tick(&live, &send);
        assert_eq!(failed.len(), 1);
        assert_eq!(sent.borrow().len(), 2, "held back");
        // Confirmed by path and digest, it goes.
        let digest = File {
            path: ".env".into(),
            mode: 0o644,
            bytes: b"A=1".to_vec(),
        }
        .sha256();
        std::fs::write(
            &live,
            serde_json::json!({"mine": {"path": folder, "confirmed": [[".env", digest]]}})
                .to_string(),
        )
        .unwrap();
        let mut again = Watch::default();
        assert!(again.tick(&live, &send).is_empty());
        assert_eq!(sent.borrow().len(), 3);
    }

    #[test]
    fn an_edit_made_while_the_library_is_unreachable_is_sent_when_it_is_back() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("mine");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), "---\nname: mine\n---\n").unwrap();
        let live = dir.path().join("live.json");
        std::fs::write(
            &live,
            serde_json::json!({"mine": {"path": folder}}).to_string(),
        )
        .unwrap();
        let sent = RefCell::new(0);
        let up = std::cell::Cell::new(false);
        let send = |_: &str, _: &[File]| {
            if !up.get() {
                anyhow::bail!("unreachable");
            }
            *sent.borrow_mut() += 1;
            Ok(())
        };
        let mut watch = Watch::default();
        assert_eq!(watch.tick(&live, &send).len(), 1);
        up.set(true);
        assert!(watch.tick(&live, &send).is_empty());
        assert_eq!(*sent.borrow(), 1);
    }
}
