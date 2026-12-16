//! Command mode for the iOS kit, through UniFFI: the words that always work,
//! a reply's agent lines, the engine's priority cards, and the line's state
//! (`CommandLine`), whose calls say what the app does.
use crate::command::{self, AgentLine, CardButton, Heard, PriorityCard};
use crate::command_line::{Action, Line, Pending, VoicePhase};
use crate::ffi_chat::ChatEngine;
use std::sync::{Arc, Mutex};

#[uniffi::export]
pub fn command_heard(text: String) -> Option<Heard> {
    command::heard(&text)
}

#[uniffi::export]
pub fn command_normalize(text: String) -> String {
    command::normalize(&text)
}

/// While muted, whether what was said was "unmute" on its own.
#[uniffi::export]
pub fn command_unmutes(text: String) -> bool {
    Line::heard_while_muted(&text)
}

#[uniffi::export]
pub fn command_agent_line(text: String) -> Option<String> {
    command::agent_line(&text)
}

#[uniffi::export]
pub fn command_agent_lines(markdown: String) -> Vec<AgentLine> {
    command::agent_lines(&markdown)
}

#[uniffi::export]
pub fn command_without_agent_lines(
    markdown: String,
    spoken: String,
    only: Option<Vec<String>>,
) -> String {
    command::without_agent_lines(&markdown, &spoken, only.as_deref())
}

#[uniffi::export]
pub fn command_read_back(card: PriorityCard, allow: bool) -> String {
    command::read_back(&card, allow)
}

#[uniffi::export]
impl ChatEngine {
    /// Every open question and approval the command feed covers, newest first.
    pub fn priority_cards(&self) -> Vec<PriorityCard> {
        self.with(|chat| command::priority_cards(&chat.state.topics, &chat.state.messages))
    }

    /// A message's Markdown without the agent lines its chat shows as rows
    /// (those `only` names, else all), as it is read aloud.
    pub fn command_spoken(
        &self,
        topic: Option<String>,
        id: String,
        only: Option<Vec<String>>,
    ) -> String {
        self.with(|chat| {
            let Some(message) = chat.find(topic.as_deref(), &id) else {
                return String::new();
            };
            let markdown = command::markdown_of(message);
            let spoken = chat.spoken_text(topic.as_deref(), &id, true);
            command::without_agent_lines(&markdown, &spoken, only.as_deref())
        })
    }
}

/// One command-mode line's state.
#[derive(uniffi::Object)]
pub struct CommandLine {
    line: Mutex<Line>,
}

impl CommandLine {
    fn with<T>(&self, f: impl FnOnce(&mut Line) -> T) -> T {
        f(&mut self.line.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[uniffi::export]
impl CommandLine {
    #[uniffi::constructor]
    pub fn new(cancel_ms: f64) -> Arc<CommandLine> {
        Arc::new(CommandLine {
            line: Mutex::new(Line::new(cancel_ms)),
        })
    }

    pub fn start(&self, newest: i64, cards: Vec<PriorityCard>) {
        self.with(|line| line.start(newest, cards));
    }

    pub fn close(&self) {
        self.with(Line::close);
    }

    pub fn cards(&self) -> Vec<PriorityCard> {
        self.with(|line| line.cards().to_vec())
    }

    pub fn pending(&self) -> Option<Pending> {
        self.with(|line| line.pending().cloned())
    }

    pub fn shown_card(&self) -> Option<PriorityCard> {
        self.with(|line| line.shown_card().cloned())
    }

    pub fn set_aside(&self) {
        self.with(Line::set_aside);
    }

    pub fn update(&self, cards: Vec<PriorityCard>) -> Vec<Action> {
        self.with(|line| line.update(cards))
    }

    pub fn phase(&self, phase: VoicePhase) -> Vec<Action> {
        self.with(|line| line.phase(phase))
    }

    pub fn hush(&self) -> Vec<Action> {
        self.with(Line::hush)
    }

    pub fn read(&self, id: String) {
        self.with(|line| line.read(&id));
    }

    pub fn heard(
        &self,
        text: String,
        looking_at: Option<String>,
        master_busy: bool,
    ) -> Option<Vec<Action>> {
        self.with(|line| line.heard(&text, looking_at.as_deref(), master_busy))
    }

    pub fn step(&self, ms: f64, phase: VoicePhase, heard: bool) -> Vec<Action> {
        self.with(|line| line.step(ms, phase, heard))
    }

    pub fn answer(&self, card: PriorityCard, allow: bool) -> Option<Action> {
        self.with(|line| line.answer(&card, allow))
    }

    pub fn press(&self, card: PriorityCard, button: CardButton) -> Action {
        self.with(|line| line.press(&card, button))
    }

    pub fn cancel(&self, spoken: bool) -> Vec<Action> {
        self.with(|line| line.cancel(spoken))
    }
}
