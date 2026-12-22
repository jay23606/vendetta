//! Agent annotations, page publishing, and UI/service call answering for `Plugin`.

use crate::plugin::{Caller, ChatChange, Plugin, change_link, chats_git};
use crate::{CALL_TIME, HELD, now_ms, pages};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::HashMap;

impl Plugin {
    /// Each live agent's current change, its newest active one not closed,
    /// as annotations the team updates carry: `change`, its link, and
    /// `change_title`. Only what changed is sent.
    fn annotate(&mut self) {
        let mut want: HashMap<String, (String, String, Option<String>)> = HashMap::new();
        let mut newest: HashMap<&str, i64> = HashMap::new();
        for change in self.store.changes.values() {
            if change.state == crate::store::State::Closed || !self.live.contains_key(&change.owner)
            {
                continue;
            }
            let active = change.active_ms.max(change.created_ms);
            if newest
                .get(change.owner.as_str())
                .is_some_and(|n| *n > active)
            {
                continue;
            }
            newest.insert(&change.owner, active);
            let title = change
                .title
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            // A pull request URL past what an annotation holds is left out.
            let pull = change
                .pr
                .as_ref()
                .map(|pr| pr.url.clone())
                .filter(|url| url.starts_with("https://") && url.chars().count() <= 120);
            want.insert(
                change.owner.clone(),
                (
                    change_link(&change.id),
                    title.chars().take(120).collect(),
                    pull,
                ),
            );
        }
        let mut set = Vec::new();
        for (key, wanted @ (link, title, pull)) in &want {
            if self.annotated.get(key) != Some(wanted) {
                set.push(json!({"conversation_key": key, "key": "change", "value": link}));
                set.push(json!({"conversation_key": key, "key": "change_title", "value": title}));
                set.push(json!({"conversation_key": key, "key": "change_pr", "value": pull}));
            }
        }
        for key in self.annotated.keys().filter(|key| !want.contains_key(*key)) {
            for name in ["change", "change_title", "change_pr"] {
                set.push(json!({"conversation_key": key, "key": name, "value": null}));
            }
        }
        if set.is_empty() {
            return;
        }
        let sent = set.chunks(512).try_for_each(|chunk| {
            self.client
                .call_timeout("annotate_agents", json!({"set": chunk}), CALL_TIME)
                .map(drop)
        });
        self.say("annotations", sent.as_ref().err());
        if sent.is_ok() {
            self.annotated = want;
        }
    }

    /// Builds one page.
    fn build(&mut self, page: &str) -> Result<Value> {
        self.context.now_ms = now_ms();
        if let Some(wanted) = pages::wanted(page) {
            return Ok(match wanted {
                pages::Wanted::Changes => pages::changes(&self.store.changes, &self.context),
                pages::Wanted::Agent(hash) => {
                    let key = self.key_of(&hash).context("No such agent")?;
                    pages::agent(page, &key, &self.store.changes, &self.context)
                }
                pages::Wanted::Team(hash) => {
                    let key = self.key_of(&hash).context("No such team")?;
                    pages::team(page, &key, &self.store.changes, &self.context)
                }
            });
        }
        self.build_view(page)?.context("No such page")
    }

    fn key_of(&self, hash: &str) -> Option<String> {
        self.context
            .people
            .keys()
            .chain(self.store.changes.values().map(|c| &c.owner))
            .find(|key| pages::short(key) == hash)
            .cloned()
    }

    /// A page built on request: published, the least recently wanted
    /// dropped when over the worker's bound.
    pub(crate) fn publish_wanted(&mut self, page: &str) -> Result<()> {
        // Opened again: a view of the work tree reads it again.
        self.reread.insert(page.to_owned());
        let built = self.build(page);
        self.reread.remove(page);
        let built = built?;
        self.held.retain(|held| held != page);
        while self.held.len() >= HELD {
            if let Some(old) = self.held.pop_front() {
                let _ = self
                    .client
                    .call_timeout("ui_remove_page", json!({"page": old}), CALL_TIME);
            }
        }
        self.client.call_timeout("ui_set_page", built, CALL_TIME)?;
        self.held.push_back(page.to_owned());
        Ok(())
    }

    /// Sets a page, saying once why the worker refused it: one page refused
    /// never ends the plugin, whose other pages and commands go on.
    fn set_page(&mut self, page: &str, built: Value) {
        let result = self.client.call_timeout("ui_set_page", built, CALL_TIME);
        self.say(&format!("page {page}"), result.as_ref().err());
    }

    /// Everything published again: the Changes page, each page held, and
    /// the nav's badge.
    pub(crate) fn publish(&mut self) -> Result<()> {
        self.annotate();
        match self.build(pages::CHANGES) {
            Ok(changes) => self.set_page(pages::CHANGES, changes),
            Err(error) => self.say("page changes", Some(&error)),
        }
        for page in self.held.clone() {
            match self.build(&page) {
                Ok(built) => self.set_page(&page, built),
                Err(_) => {
                    let _ = self.client.call_timeout(
                        "ui_remove_page",
                        json!({"page": page}),
                        CALL_TIME,
                    );
                    self.held.retain(|held| *held != page);
                }
            }
        }
        let badge = self
            .store
            .changes
            .values()
            .filter(|c| pages::counts(c))
            .count();
        if self.badge != Some(badge) {
            let set = self.client.call_timeout(
                "ui_set_contributions",
                json!({"contributions": pages::contributions(badge),
                    "on_demand": ["change-", "commits-", "commit-", "work-", "turn-", "agent-", "team-"],
                    "fresh": ["work-", "turn-"]}),
                CALL_TIME,
            );
            self.say("contributions", set.as_ref().err());
            if set.is_ok() {
                self.badge = Some(badge);
            }
        }
        Ok(())
    }

    /// A call waiting for this plugin: a page's action or a command. Whether the
    /// pages are to be built again. One the worker gave up on by now is dropped; a
    /// connection that ended ends the main loop itself.
    pub(crate) fn answer(&mut self, call: u64) -> bool {
        let taken = self
            .client
            .call_timeout("ui_take", json!({"call": call}), CALL_TIME);
        self.say("reading a call", taken.as_ref().err());
        let Ok(taken) = taken else {
            return false;
        };
        let action = taken["action"].as_str().unwrap_or_default().to_owned();
        let outcome = if taken["node"].is_null() && taken.get("caller").is_some() {
            let caller: Caller =
                serde_json::from_value(taken["caller"].clone()).unwrap_or_default();
            self.command(&action, &taken["args"], &caller)
        } else {
            self.action(&action, &taken)
        };
        // Refused, its list is not what the page shows.
        let changed = outcome.is_ok() || action == "close_deleted";
        let reply = match outcome {
            Ok(result) => json!({"call": call, "result": result}),
            Err(error) => json!({"call": call, "error": format!("{error:#}")}),
        };
        let replied = self.client.call_timeout("ui_reply", reply, CALL_TIME);
        self.say("answering a call", replied.as_ref().err());
        changed
    }

    /// A click on a node or contribution of this plugin's.
    pub(crate) fn action(&mut self, action: &str, taken: &Value) -> Result<Value> {
        match action {
            "chat_changes" => {
                let key = taken["context"]["conversation_key"]
                    .as_str()
                    .context("Open it from a chat")?;
                Ok(json!({"on": {"page": format!("agent-{}", pages::short(key))}}))
            }
            "load" | "more" => {
                let page = taken["page"].as_str().context("A page's action")?;
                self.load(page, &taken["args"], action == "more")?;
                Ok(json!({}))
            }
            "close_deleted" => self.close_deleted(taken),
            other => bail!("Unknown action {other}"),
        }
    }

    /// Each chat's change totals and pull request, for the app's rows
    /// (`chats_git`): `{chats: [{owner, added, removed, state, pr?}]}`.
    pub(crate) fn chats_git(&self) -> Value {
        let totals: Vec<ChatChange> = self
            .store
            .changes
            .values()
            .map(|change| ChatChange {
                owner: &change.owner,
                state: change.state,
                active_ms: change.active_ms,
                added: change.latest().map_or(0, |r| r.add),
                removed: change.latest().map_or(0, |r| r.del),
                pr: change.pr.as_ref().map(|pr| (pr.number, pr.state.as_str())),
            })
            .collect();
        chats_git(&totals)
    }
}
