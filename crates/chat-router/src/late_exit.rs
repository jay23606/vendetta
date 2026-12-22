//! An agent that a chat's `/stop` or `/delete` signaled and that takes its
//! time to exit: what is sent there meanwhile waits, and once that exact
//! process is gone, the stop or the deletion finishes and what waited goes.

use super::*;

/// How many messages, as a sentence's subject.
fn messages(count: usize) -> String {
    match count {
        1 => "The message you sent meanwhile goes".to_owned(),
        count => format!("The {count} messages you sent meanwhile go"),
    }
}

impl Router {
    /// Owner input to a chat whose agent was told to exit, `prompt` when it
    /// is a message for the agent: it waits for the exit, unless the chat is
    /// then deleted. Anything else is refused.
    pub(super) fn input_while_exiting(
        &mut self,
        update: &Incoming,
        index: usize,
        prompt: bool,
    ) -> Result<()> {
        let topic = &self.state.topics[index];
        let Some(Pending::Terminate { sequence, delete }) = topic.pending else {
            anyhow::bail!("No stop is under way");
        };
        let (key, process) = (topic.conversation_key.clone(), topic.process_key.clone());
        if delete {
            return self.rejected_input(update, Refusal::Deleting, "This chat's agent is still stopping, and the chat is deleted once it has exited. Nothing was sent.");
        }
        if update.sequence < sequence {
            return self.rejected_input(
                update,
                Refusal::Stopping,
                "This was sent before the agent was stopped. It was dropped.",
            );
        }
        if !prompt {
            return self.rejected_input(update, Refusal::Stopping, "The agent is still stopping. Nothing was done; try again once this chat says that it exited.");
        }
        if !self.hold_input(update, &key, &process, "16 messages already wait for the agent to exit. This one was not sent or held; send it again once this chat says that it exited.")? {
            return Ok(());
        }
        if !self.show_waiting(update)? {
            self.notice(
                &update.destination,
                "Held: it goes to the agent once it has exited and its conversation is restored.",
            )?;
        }
        Ok(())
    }

    /// Finishes each stop and deletion whose exact process has exited since.
    /// One gone from the listing without proof of its exit keeps its chat
    /// waiting until the fence's timeout.
    pub(super) fn settle_exits(&mut self, agents: &[Agent]) -> Result<()> {
        let mut result = Ok(());
        for index in 0..self.state.topics.len() {
            let topic = &self.state.topics[index];
            let Some(Pending::Terminate { sequence, delete }) = topic.pending else {
                continue;
            };
            let listed = agents
                .iter()
                .any(|agent| agent.process_key == topic.process_key);
            if listed || topic.deleted {
                continue;
            }
            match self.exited(index) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    result = result.and(Err(error));
                    continue;
                }
            }
            self.active()?;
            let key = self.state.topics[index].conversation_key.clone();
            // Resumed elsewhere meanwhile: nothing here may touch the new run.
            let runs = agents.iter().any(|agent| agent.conversation_key == key);
            self.state.topics[index].pending = None;
            self.save()?;
            result = result.and(if delete {
                self.finish_deletion(index, sequence, runs)
            } else {
                self.finish_stop(index, sequence, runs)
            });
        }
        result
    }

    /// Whether the topic's exact process is known to have exited: the history
    /// says so, or, holding nothing of it, the worker finds it gone.
    fn exited(&mut self, index: usize) -> Result<bool> {
        let topic = &self.state.topics[index];
        let (key, process) = (topic.conversation_key.clone(), topic.process_key.clone());
        let history = self.call("list_history", json!({"conversation_key": key}))?;
        let entries = history["entries"]
            .as_array()
            .context("History is unavailable")?;
        let recorded = entries.iter().find(|entry| {
            entry["conversation_key"] == key.as_str() && entry["process_key"] == process.as_str()
        });
        Ok(match recorded {
            Some(entry) => entry["exited"] == true,
            None => self.control.process_gone(&process).0,
        })
    }

    fn finish_stop(&mut self, index: usize, sequence: i64, runs: bool) -> Result<()> {
        let topic = &self.state.topics[index];
        let key = topic.conversation_key.clone();
        let destination = topic
            .destination
            .clone()
            .context("Agent topic is unbound")?;
        let dropped = self.drop_held_before(&key, sequence)?;
        let archived = if runs { Ok(true) } else { self.archive(index) };
        let waiting = self.held_prompts.get(&key).map_or(0, |held| held.len());
        let then = match (runs, waiting) {
            (false, 0) => {
                "The conversation and topic are preserved; send a new prompt here to restore it."
                    .to_owned()
            }
            (false, count) => format!("{} to its restored conversation now.", messages(count)),
            (true, 0) => "Its conversation already runs again.".to_owned(),
            (true, count) => format!(
                "Its conversation already runs again. {} there now.",
                messages(count)
            ),
        };
        let dropped = dropped.map_or(String::new(), |dropped| format!(" {dropped}"));
        let said = self.notice(
            &destination,
            &format!("Agent exit confirmed.{dropped} {then}"),
        );
        self.send_held(index)?;
        archived.map(|_| ()).and(said)
    }

    fn finish_deletion(&mut self, index: usize, sequence: i64, runs: bool) -> Result<()> {
        if runs {
            let destination = self.state.topics[index]
                .destination
                .clone()
                .context("Agent topic is unbound")?;
            return self.notice(&destination, "The agent exited, but its conversation already runs again, so nothing was deleted. Send /delete again to delete it.");
        }
        self.delete_exited(index, sequence)
    }

    /// Sends what waited for the topic's agent to exit, in order, each as if
    /// it came now: the first restores the conversation.
    fn send_held(&mut self, index: usize) -> Result<()> {
        let key = self.state.topics[index].conversation_key.clone();
        let Some(mut held) = self.held_prompts.remove(&key) else {
            return Ok(());
        };
        while let Some(mut update) = held.updates.pop_front() {
            self.release_held_input(&key, update.sequence);
            if let Some((_, process)) = &mut update.album_target {
                process.clone_from(&self.state.topics[index].process_key);
            }
            self.dispatch_collected_input(&update)?;
            // It waits again, as for the restored terminal: so does the rest.
            if self.held_prompts.contains_key(&key) {
                for update in held.updates {
                    self.release_held_input(&key, update.sequence);
                    self.hold_followup_prompt(&update, &key)?;
                }
                break;
            }
        }
        Ok(())
    }
}
