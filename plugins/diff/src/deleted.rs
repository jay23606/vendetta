//! Changes of deleted chats: closed as the chat goes when their branch is gone
//! too, and the rest together when the owner says so.

use crate::plugin::Plugin;
use crate::store::State;
use crate::{CALL_TIME, now_ms, pages};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    time::Instant,
};
use vendetta_protocol::{DeletionState, rpc::deletions::Deletions};

impl Plugin {
    /// Reads which conversations were deleted: the worker's journal alone says
    /// so, never a chat's absence, which is also how one ended long ago, or on
    /// a worker out of reach, looks.
    fn read_deletions(&mut self) -> Result<()> {
        let since = self.deletions.map_or(json!({}), |n| json!({"since": n}));
        let reply = self
            .client
            .call_timeout("deletions_list", since, CALL_TIME)?;
        let reply: Deletions = serde_json::from_value(reply)?;
        self.deletions = reply.generation;
        if !reply.unchanged {
            // As the history reads them: the rest are not carried out.
            let deleted = reply.requests.into_iter().filter(|request| {
                matches!(
                    request.state,
                    DeletionState::Ready | DeletionState::Uncertain | DeletionState::Deleted
                )
            });
            self.deleted = Some(deleted.map(|request| request.conversation_key).collect());
        }
        Ok(())
    }

    /// Closes the open changes whose chat was deleted since last looked and
    /// whose branch is gone; those that still have it stay open. Each is looked
    /// at once. The first time ever closes none: what was left open before is
    /// the owner's to close. Whether any changed.
    pub(crate) fn chats_deleted(&mut self) -> bool {
        self.deleting = false;
        if self.deletions_stale {
            let read = self.read_deletions();
            self.say("deletions", read.as_ref().err());
            if read.is_ok() {
                self.deletions_stale = false;
                self.unread.clear();
            }
        }
        let Some(deleted) = &self.deleted else {
            return false;
        };
        let owners = self.store.changes.values().map(|change| &change.owner);
        self.context.deleted = owners
            .filter(|owner| deleted.contains(*owner) && !self.live.contains_key(*owner))
            .cloned()
            .collect();
        if !self.store.deletions_read {
            for change in self.store.changes.values_mut() {
                change.chat_deleted = deleted.contains(&change.owner);
            }
            self.store.deletions_read = true;
            self.save_said();
            return true;
        }
        let mut changed = false;
        let mut repos: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for change in self.store.changes.values_mut() {
            if change.chat_deleted
                || !self.context.deleted.contains(&change.owner)
                || self.unread.contains(&change.id)
            {
                continue;
            }
            if change.state == State::Open && change.range.is_none() {
                let repo = repos.entry(change.repo.common.clone()).or_default();
                repo.push(change.id.clone());
            } else {
                change.chat_deleted = true;
                changed = true;
            }
        }
        // For at most a pass, whatever the repos and changes: the rest next turn.
        let started = Instant::now();
        let mut looked = false;
        'repos: for (common, ids) in repos {
            if (self.stopping)() || (looked && started.elapsed() >= self.pass) {
                self.deleting = true;
                break;
            }
            // One fetch a repo, which also lists its branches.
            let fetched = self.mirror(&common).and_then(|mirror| {
                if mirror.fetch(&common)? {
                    mirror.maintain();
                }
                Ok(())
            });
            self.say(
                &format!("deleted chats' changes in {}", common.display()),
                fetched.as_ref().err(),
            );
            self.cache.fetched();
            if fetched.is_err() {
                looked = true;
                self.unread.extend(ids);
                continue;
            }
            for id in ids {
                if (self.stopping)() || (looked && started.elapsed() >= self.pass) {
                    self.deleting = true;
                    break 'repos;
                }
                let mirror = self.mirrors.get_mut(&common).expect("fetched");
                let change = self.store.changes.get_mut(&id).expect("listed above");
                if change
                    .branch
                    .as_ref()
                    .is_none_or(|branch| mirror.branch_gone(branch))
                {
                    // Merged just before its branch went, it is merged, not closed.
                    let now = now_ms();
                    let read = change.refresh(mirror, now);
                    change.branch_gone = true;
                    if change.state == State::Open {
                        change.close(now);
                    }
                    self.say(&format!("change {id}"), read.as_ref().err());
                }
                self.store
                    .changes
                    .get_mut(&id)
                    .expect("listed above")
                    .chat_deleted = true;
                looked = true;
                changed = true;
            }
        }
        if changed {
            self.save_said();
        }
        changed
    }

    fn save_said(&mut self) {
        let saved = self.save();
        self.say("saving changes", saved.as_ref().err());
    }

    /// The owner's one action over the open changes of deleted chats: closes
    /// those whose branch is gone, or all, as the page listed them (`set`).
    pub(crate) fn close_deleted(&mut self, taken: &Value) -> Result<Value> {
        ensure!(
            taken["caller"]["owner"] == true,
            "Only the owner closes the changes of deleted chats"
        );
        let args = &taken["args"];
        let of = pages::OfDeleted::read(&self.store.changes, &self.context);
        ensure!(
            args["set"] == of.set().as_str(),
            "These changes are not the ones listed any more: look again"
        );
        let mut ids: HashSet<String> = of.gone.iter().map(|c| c.id.clone()).collect();
        match args["close"].as_str() {
            Some("gone") => {}
            Some("all") => ids.extend(of.there.iter().map(|c| c.id.clone())),
            _ => bail!("Say which to close"),
        }
        let now = now_ms();
        for id in &ids {
            self.store
                .changes
                .get_mut(id)
                .expect("just read")
                .close(now);
        }
        self.save()?;
        self.watch.watch(&self.watched());
        Ok(json!({}))
    }
}
