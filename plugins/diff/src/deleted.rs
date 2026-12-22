//! Changes of deleted chats: closed as the chat goes when their branch is gone
//! too, and the rest together when the owner says so.

use crate::plugin::Plugin;
use crate::store::State;
use crate::{CALL_TIME, git, now_ms, pages};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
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

    /// Which changes' chats are deleted, reading the journal again when it moved:
    /// one that still runs is not.
    pub(crate) fn find_deleted(&mut self) {
        if self.deletions_stale {
            let read = self.read_deletions();
            self.say("deletions", read.as_ref().err());
            if read.is_ok() {
                self.deletions_stale = false;
                self.unread.clear();
            }
        }
        let Some(deleted) = &self.deleted else { return };
        let owners = self.store.changes.values().map(|change| &change.owner);
        self.context.deleted = owners
            .filter(|owner| deleted.contains(*owner) && !self.live.contains_key(*owner))
            .cloned()
            .collect();
        // Judged by the rule for the other kind of chat, one is read again from the main
        // loop: what a live chat's branch reads as must not close a deleted one's.
        for change in self.store.changes.values_mut() {
            let deleted = self.context.deleted.contains(&change.owner);
            if change.state == State::Open && change.now_deleted(deleted) {
                let common = change.repo.common.clone();
                self.unfinished.insert(common, String::new());
            }
        }
    }

    /// Closes the open changes whose chat was deleted since last looked and
    /// whose branch is gone; those that still have it stay open. Each is looked
    /// at once. The first time ever closes none: what was left open before is
    /// the owner's to close. Whether any changed.
    pub(crate) fn chats_deleted(&mut self) -> bool {
        self.deleting = false;
        let Some(deleted) = &self.deleted else {
            return false;
        };
        if !self.store.deletions_read {
            for change in self.store.changes.values_mut() {
                change.chat_deleted = deleted.contains(&change.owner);
            }
            self.store.deletions_read = true;
            self.save_said();
            return true;
        }
        let now = now_ms();
        let mut changed = false;
        let mut repos: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for change in self.store.changes.values_mut() {
            if change.chat_deleted
                || !self.context.deleted.contains(&change.owner)
                || self.unread.contains(&change.id)
                || change.put_off(now).is_some()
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
            self.read_loose(&common);
            for id in ids {
                if (self.stopping)() || (looked && started.elapsed() >= self.pass) {
                    self.deleting = true;
                    break 'repos;
                }
                looked = true;
                changed = true;
                // Merged just before its branch went, it is merged, not closed:
                // while that cannot be told it stays open, and is tried again.
                let now = now_ms();
                let known = self.stands(&id) || self.read_change(&id, now).1.is_ok();
                let change = self.store.changes.get_mut(&id).expect("listed above");
                if known {
                    change.chat_deleted = true;
                    if change.state == State::Open && change.branch_gone {
                        change.close(now);
                    }
                } else if change.put_off(now).is_none() {
                    change.wait_after(now, None);
                }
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

    /// Whether nothing a fetched repo's change was judged by has moved since.
    fn stands(&mut self, id: &str) -> bool {
        let change = &self.store.changes[id];
        let mirror = self.mirrors.get_mut(&change.repo.common);
        mirror.is_some_and(|mirror| change.stands(mirror))
    }

    /// Judges deleted chats' open changes again, as closing them is for good: a
    /// fetch for each repo whose refs moved, and only the changes that concerns. One
    /// whose repo cannot be read is not known gone. All within [`Self::look`], the
    /// git call under way included, or none closes; the main loop reads the rest.
    fn look_again(&mut self) -> Result<()> {
        let until = Instant::now() + self.look;
        let mut repos: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
        for change in self.store.changes.values() {
            if pages::of_deleted(change, &self.context) && change.range.is_none() {
                let repo = repos.entry(change.repo.common.clone()).or_default();
                repo.push(change.id.clone());
            }
        }
        git::within(until, || {
            for (common, ids) in repos {
                let fetched = self
                    .mirror(&common)
                    .and_then(|mirror| mirror.fetch_moved(&common));
                self.in_time(until, &common)?;
                self.cache.fetched();
                if fetched.is_ok() {
                    self.read_loose(&common);
                }
                for id in ids {
                    if fetched.is_ok() && self.stands(&id) {
                        continue;
                    }
                    let change = self.store.changes.get_mut(&id).expect("listed above");
                    if fetched.is_err() {
                        change.unknown();
                        continue;
                    }
                    let wait = change.wait.clone();
                    // Failed, it is not known gone, and has said why.
                    let _ = self.read_change(&id, now_ms());
                    let read = self.in_time(until, &common);
                    if read.is_err() {
                        // Cut short, it did not fail: it is not put off.
                        self.store.changes.get_mut(&id).expect("just read").wait = wait;
                    }
                    read?;
                }
            }
            Ok(())
        })
    }

    fn in_time(&mut self, until: Instant, common: &Path) -> Result<()> {
        if Instant::now() < until {
            return Ok(());
        }
        self.unfinished.insert(common.to_owned(), String::new());
        bail!(
            "Their branches could not all be read in time, so nothing was closed. Try again in a minute"
        )
    }

    /// The owner's one action over the open changes of deleted chats: closes
    /// those whose branch is gone, or all, as the page listed them (`set`).
    pub(crate) fn close_deleted(&mut self, taken: &Value) -> Result<Value> {
        ensure!(
            taken["caller"]["owner"] == true,
            "Only the owner closes the changes of deleted chats"
        );
        let args = &taken["args"];
        let shown = args["set"].as_str().context("Say which to close")?;
        let close_all = match args["close"].as_str() {
            Some("gone") => false,
            Some("all") => true,
            _ => bail!("Say which to close"),
        };
        let looked = self.look_again();
        // What it learned is kept, whatever closes.
        self.save()?;
        looked?;
        let of = pages::OfDeleted::read(&self.store.changes, &self.context);
        if shown != of.set() {
            bail!("These changes are not the ones listed any more: look again");
        }
        let mut ids: HashSet<String> = of.gone.iter().map(|c| c.id.clone()).collect();
        if close_all {
            ids.extend(of.there.iter().map(|c| c.id.clone()));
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
