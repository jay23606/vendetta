//! List ordering/holding, draft persistence, conversation lookup, and panel state for `ChatView`.
use super::{ChatView, Focus, Lifecycle, composer, conversation_hashes, drafts, hold, list};
use vendetta_kit::models::Topic;

impl ChatView {
    /// Whether the list's rows keep their order: a key went to it within
    /// [`hold`].
    pub(super) fn holding(&self) -> bool {
        self.focus == Focus::List && self.list_key_at.is_some_and(|at| at.elapsed() < hold())
    }

    /// The rows again after a frame: while the list holds its order, the
    /// same chats stay where they were; one added or gone lists them anew.
    pub(super) fn relist(&mut self) {
        if self.holding() {
            let rows = list::rows(&self.model, &self.filter);
            // The same chats where they were, each as it is now: a chat that
            // exited changes its band, not which chat it is.
            let kept: Option<Vec<list::Row>> = (rows.len() == self.rows.len())
                .then(|| {
                    self.rows
                        .iter()
                        .map(|old| rows.iter().find(|row| row.same_place(old)).cloned())
                        .collect()
                })
                .flatten();
            if let Some(kept) = kept {
                self.held = kept != rows;
                self.rows = kept;
                self.restore_drafts();
                return;
            }
        }
        self.held = false;
        self.rebuild();
    }

    /// Moves the selected chat one slot up (`delta < 0`) or down (`delta > 0`)
    /// among its siblings, synced to all apps: those of its depth beneath the
    /// same manager in its band (pinned, declared, live, exited).
    pub(super) fn reorder_selected(&mut self, delta: isize) {
        let Some(list::Row::Chat { topic, .. }) = self.rows.get(self.selected).cloned() else {
            return;
        };
        if self
            .model
            .chat
            .state
            .topics
            .get(&topic)
            .is_some_and(|t| t.master)
        {
            return;
        }
        // Find section bounds surrounding `self.selected`.
        let sec_start = (0..=self.selected)
            .rev()
            .find(|&i| matches!(self.rows[i], list::Row::Section { .. }))
            .map_or(0, |i| i + 1);
        let sec_end = ((self.selected + 1)..self.rows.len())
            .find(|&i| matches!(self.rows[i], list::Row::Section { .. }))
            .unwrap_or(self.rows.len());
        let section: Vec<(String, (u32, Option<vendetta_app_wire::ListBand>))> = (sec_start
            ..sec_end)
            .filter_map(|i| match &self.rows[i] {
                list::Row::Chat { topic, depth, band } => Some((topic.clone(), (*depth, *band))),
                list::Row::Section { .. } => None,
            })
            .collect();
        let places: Vec<_> = section.iter().map(|(_, place)| *place).collect();
        let siblings: Vec<String> =
            vendetta_list_order::siblings(&places, self.selected - sec_start)
                .into_iter()
                .map(|at| section[at].0.clone())
                .collect();
        let Some(pos) = siblings.iter().position(|t| t == &topic) else {
            return;
        };
        let target = if delta < 0 {
            if pos == 0 {
                return;
            }
            pos - 1
        } else {
            if pos + 1 >= siblings.len() {
                return;
            }
            pos + 1
        };
        let mut next = siblings;
        next.swap(pos, target);
        self.model.reorder_agents(next);
        self.list_key_at = None;
        self.rebuild();
        if let Some(new_idx) = self
            .rows
            .iter()
            .position(|r| r.topic() == Some(topic.as_str()))
        {
            self.selected = new_idx;
        }
    }

    pub(super) fn rebuild(&mut self) {
        self.held = false;
        self.restore_drafts();
        let selected = self.rows.get(self.selected).cloned();
        self.rows = list::rows(&self.model, &self.filter);
        if let Some(selected) = selected
            && let Some(index) = self.rows.iter().position(|row| *row == selected)
        {
            self.selected = index;
        }
        self.selected = crate::select::within(self.selected, self.rows.len());
    }

    /// Each chat's unread replies, by its conversation's hash and its fleet
    /// key's, for the switcher's rows.
    pub(crate) fn unread_by_conversation(&self) -> std::collections::HashMap<String, usize> {
        let mut out = std::collections::HashMap::new();
        for topic in self.model.chat.state.topics.values() {
            let unread = self.model.unread(&topic.id);
            if unread == 0 {
                continue;
            }
            // Two places holding one session share the hash links name it by.
            if let Some(hash) = &topic.conversation {
                out.entry(hash.clone()).or_insert(unread);
            }
            if let Some(hash) = &topic.fleet_key {
                out.insert(hash.clone(), unread);
            }
        }
        out
    }

    /// What the owner did with each chat, and its git, by conversation.
    pub(crate) fn lifecycle_by_conversation(&self) -> std::collections::HashMap<String, Lifecycle> {
        let mut out = std::collections::HashMap::new();
        for topic in self.model.chat.state.topics.values() {
            let lifecycle = Lifecycle {
                topic: topic.id.clone(),
                snoozed_until_ms: topic.snoozed_until_ms,
                settled: topic.settled.is_some(),
                git: topic.git,
            };
            // Two places holding one session share the hash links name it by.
            if let Some(hash) = &topic.conversation {
                out.entry(hash.clone()).or_insert_with(|| lifecycle.clone());
            }
            if let Some(hash) = &topic.fleet_key {
                out.insert(hash.clone(), lifecycle);
            }
        }
        out
    }

    /// This worker's id in its coordinator's fleet, once known.
    pub(crate) fn own_worker(&self) -> Option<&str> {
        self.own_worker.as_deref()
    }

    pub(crate) fn open(&self) -> Option<&Topic> {
        self.model.topic(self.model.open.as_deref()?)
    }

    /// The open chat's conversation hashes, by its key and its fleet key:
    /// none with no chat open.
    pub(crate) fn open_hashes(&self) -> Vec<String> {
        self.open()
            .map(|topic| {
                topic
                    .conversation
                    .iter()
                    .chain(topic.fleet_key.iter())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The message to write in the owner's editor, once Alt+Shift+E asked.
    pub(crate) fn take_edit(&mut self) -> Option<String> {
        std::mem::take(&mut self.edit_wanted).then(|| self.composer.text().to_owned())
    }

    /// What came back from the owner's editor: the box's new text, what it
    /// names kept; an editor that failed leaves it as it was.
    pub(crate) fn edited(&mut self, edited: anyhow::Result<Option<String>>) {
        match edited {
            Ok(Some(text)) => {
                let mentioned = self.composer.mentioned().to_vec();
                self.composer.restore(&text, mentioned);
                self.focus = Focus::Composer;
                if let Some(topic) = self.composer_topic.clone() {
                    self.remember_draft(&topic);
                    self.drafts.save(false);
                }
            }
            Ok(None) => {
                self.model.toast = Some((
                    "The editor quit with an error; the message is as it was.".into(),
                    true,
                ));
            }
            Err(error) => self.model.toast = Some((format!("{error:#}"), true)),
        }
        self.generation += 1;
    }

    /// Takes this view's images off the screen while another program has it.
    pub(crate) fn hide_images(&mut self) {
        self.images.clear();
        self.generation += 1;
    }

    /// Opens a chat: its draft in the composer, read, its commands asked for.
    pub(crate) fn open_chat(&mut self, topic: &str) {
        if let Some(open) = self.model.open.clone().filter(|open| open != topic) {
            self.previous_chat = Some(open);
        }
        self.keep_draft();
        self.model.open_chat(topic);
        let ui = self.model.ui(topic);
        let draft = ui.draft.clone();
        let reply = ui.reply_to.clone();
        let mentioned = ui.mentioned.clone();
        self.composer.restore(&draft, mentioned);
        self.composer.reply_to = reply;
        self.composer.answering = false;
        self.composer_topic = Some(topic.to_owned());
        if draft.contains('@') {
            self.model.ask_people(topic);
        }
        self.generation += 1;
        if let Some(index) = self.rows.iter().position(|row| row.topic() == Some(topic)) {
            self.selected = index;
        }
        self.focus = Focus::Chat;
        self.flush();
    }

    pub(super) fn keep_draft(&mut self) {
        if let Some(topic) = self.composer_topic.take() {
            let text = self.composer.text().to_owned();
            let reply = self.composer.reply_to.clone();
            let mentioned = self.composer.mentioned().to_vec();
            self.remember_draft(&topic);
            self.drafts.save(true);
            let ui = self.model.ui(&topic);
            ui.draft = text;
            ui.reply_to = reply;
            ui.mentioned = mentioned;
        }
    }

    /// Keeps the composer's draft, its reply and what it names, as `topic`'s
    /// for the next run.
    pub(super) fn remember_draft(&mut self, topic: &str) {
        let draft = drafts::Draft {
            text: self.composer.text().to_owned(),
            reply_to: self.composer.reply_to.clone(),
            mentions: self
                .composer
                .mentioned()
                .iter()
                .map(|m| (m.kind.to_owned(), m.id.clone(), m.name.clone()))
                .collect(),
        };
        if let Some(chat) = self.model.topic(topic) {
            self.drafts.set(drafts::key(chat), draft);
        }
    }

    /// Drops `topic`'s kept draft, as it went.
    pub(super) fn forget_draft(&mut self, topic: &str) {
        if let Some(chat) = self.model.topic(topic) {
            self.drafts.set(drafts::key(chat), drafts::Draft::default());
        }
    }

    /// Puts the drafts kept from an earlier run into the chats that have none.
    pub(super) fn restore_drafts(&mut self) {
        if self.drafts.kept.is_empty() {
            return;
        }
        let found: Vec<(String, drafts::Draft)> = self
            .model
            .chat
            .state
            .topics
            .values()
            .filter_map(|t| Some((t.id.clone(), self.drafts.get(&drafts::key(t))?.clone())))
            .collect();
        for (topic, draft) in found {
            let mentioned: Vec<composer::Mention> = draft
                .mentions
                .iter()
                .filter_map(|(kind, id, name)| {
                    Some(composer::Mention {
                        kind: composer::Mention::kind_of(kind)?,
                        id: id.clone(),
                        name: name.clone(),
                        details: Vec::new(),
                    })
                })
                .collect();
            if self.composer_topic.as_deref() == Some(topic.as_str()) {
                if self.composer.text().is_empty() {
                    self.composer.restore(&draft.text, mentioned);
                    self.composer.reply_to = draft.reply_to;
                }
                continue;
            }
            let ui = self.model.ui(&topic);
            if ui.draft.is_empty() {
                ui.draft = draft.text;
                ui.reply_to = draft.reply_to;
                ui.mentioned = mentioned;
            }
        }
    }

    /// Writes the drafts at once, as the chooser closes.
    pub(crate) fn save_drafts(&mut self) {
        if let Some(topic) = self.composer_topic.clone() {
            self.remember_draft(&topic);
        }
        self.drafts.save(true);
    }

    pub(super) fn close_chat(&mut self) {
        self.keep_draft();
        if let Some(open) = self.model.open.take() {
            self.model.clear_tool_details(&open);
            self.previous_chat = Some(open);
        }
        self.drawn = None;
        self.focus = Focus::List;
    }

    /// Opens the chat of an agent the switcher names, by its conversation
    /// key, and on a coordinator its worker's id: false when no chat has it yet.
    /// The chat of the conversation `key` names, when the app lists it.
    pub(super) fn conversation_topic(&self, key: &str) -> Option<String> {
        let topics = &self.model.chat.state.topics;
        let hashes = conversation_hashes(key, self.own_worker.as_deref());
        let named = |of: fn(&Topic) -> Option<&str>| {
            hashes
                .iter()
                .find_map(|hash| topics.values().find(|t| of(t) == Some(hash)))
        };
        // Its own chat before one of the same session in another place.
        named(|t| t.fleet_key.as_deref())
            .or_else(|| named(|t| t.conversation.as_deref()))
            .map(|t| t.id.clone())
    }

    /// Marks the chat of the conversation `key` names as read: false when
    /// the app doesn't list it.
    pub(crate) fn mark_conversation_read(&mut self, key: &str) -> bool {
        let Some(topic) = self.conversation_topic(key) else {
            return false;
        };
        self.model.mark_read(&topic);
        self.flush();
        true
    }

    /// Marks every chat as read.
    pub(crate) fn mark_all_read(&mut self) {
        self.model.mark_all_read();
        self.flush();
    }

    pub(crate) fn open_conversation(&mut self, key: &str) -> bool {
        let found = self.conversation_topic(key);
        match found {
            Some(topic) => {
                self.open_chat(&topic);
                true
            }
            None => {
                if let Some(hash) = conversation_hashes(key, self.own_worker.as_deref())
                    .into_iter()
                    .next()
                {
                    self.model.want(hash);
                }
                false
            }
        }
    }

    /// The transcript's lines from the bottom it shows, and whether it is at the end.
    pub(super) fn at_bottom(&self) -> bool {
        let Some(topic) = self.model.open.as_deref() else {
            return false;
        };
        self.model
            .chats
            .get(topic)
            .is_none_or(|ui| ui.view.scroll == 0)
    }

    pub(super) fn mark_read(&mut self) {
        if let Some(topic) = self.model.open.clone() {
            self.model.mark_read(&topic);
            self.flush();
        }
    }

    // MARK: Keys

    /// Shows no chat, for the preview while its agent's chat is not listed yet.
    pub(crate) fn close_open(&mut self) {
        if self.model.open.is_some() {
            self.close_chat();
        }
    }

    /// The message box of the open chat takes the keys.
    pub(crate) fn write(&mut self) {
        if self.model.open.is_some() {
            self.focus = Focus::Composer;
        }
    }

    /// Scrolls the open chat from the preview, up when `by` is positive;
    /// zero goes to the newest message.
    pub(crate) fn scroll_panel(&mut self, by: isize) {
        if by == 0 {
            if let Some(topic) = self.model.open.clone() {
                self.model.ui(&topic).view.scroll = 0;
                self.mark_read();
            }
        } else {
            self.scroll(by);
        }
        self.flush();
    }
}
