//! Command mode's line on one device, beside its voice loop: which priority
//! cards are announced as they arrive and which the owner set aside, what a
//! word that always works does, an approval answered by voice read back and
//! sent once its cancel window passes, and when the tick plays while the
//! Master thinks. The app owns the timers, the voice and the buttons: each
//! call returns what it should do (`CommandAction`).
use crate::command::{self, CardKind, CommandWord, PriorityCard, Subject};
use serde::Serialize;
use std::collections::HashSet;

/// The voice loop's phase, as both apps' voice modes name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum VoicePhase {
    Listening,
    Sending,
    Waiting,
    Speaking,
    Muted,
    Paused,
    NeedsScreen,
}

impl VoicePhase {
    pub fn read(name: &str) -> VoicePhase {
        match name {
            "sending" => VoicePhase::Sending,
            "waiting" => VoicePhase::Waiting,
            "speaking" => VoicePhase::Speaking,
            "muted" => VoicePhase::Muted,
            "paused" => VoicePhase::Paused,
            "needsScreen" => VoicePhase::NeedsScreen,
            _ => VoicePhase::Listening,
        }
    }

    fn thinking(self) -> bool {
        matches!(self, VoicePhase::Sending | VoicePhase::Waiting)
    }
}

/// What the app does for the line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum CommandAction {
    /// Something arrived the owner did not ask for: said after an earcon.
    Announce {
        id: String,
        text: String,
    },
    Say {
        id: String,
        text: String,
    },
    Mute {
        on: bool,
    },
    Repeat,
    StopReading,
    /// Ends the Master's turn, as Stop does.
    StopMaster,
    /// Ends command mode.
    Leave,
    /// Presses a card's button on its message.
    Press {
        topic: String,
        message: String,
        button: command::CardButton,
    },
    /// Starts or stops the soft tick.
    Tick {
        on: bool,
    },
}

/// An answer by voice on its way: read back, then sent once `left_ms` pass
/// while nothing holds it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct PendingAnswer {
    pub card: PriorityCard,
    pub allow: bool,
    pub left_ms: f64,
    pub total_ms: f64,
    /// The read-back is being read: the countdown starts after it.
    pub reading: bool,
    pub read_id: String,
}

/// How long an answer by voice waits for "cancel", unless a test says.
pub const CANCEL_MS: f64 = 3000.0;

#[derive(Debug, Default)]
pub struct Line {
    cancel_ms: f64,
    /// Cards waiting now, newest first.
    cards: Vec<PriorityCard>,
    /// Cards already shown when first seen: spoken only when new.
    announced: HashSet<String>,
    /// Cards older than the newest message when the line opened are shown, never announced.
    since: i64,
    /// Cards the owner set aside ("Back to call") until another arrives.
    set_aside: HashSet<String>,
    pending: Option<PendingAnswer>,
    /// Stop silenced the tick until the Master's next turn.
    hushed: bool,
    ticking: bool,
    closed: bool,
    /// Makes each said text's id its own.
    said: u64,
}

impl Line {
    pub fn new(cancel_ms: f64) -> Line {
        Line {
            cancel_ms,
            ..Line::default()
        }
    }

    /// Opens the line: what waits now is shown, never announced. `newest`
    /// is the newest message's time of any chat.
    pub fn start(&mut self, newest: i64, cards: Vec<PriorityCard>) {
        self.since = newest;
        self.announced
            .extend(cards.iter().map(|card| card.message.clone()));
        self.cards = cards;
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.pending = None;
        self.ticking = false;
    }

    pub fn cards(&self) -> &[PriorityCard] {
        &self.cards
    }

    pub fn pending(&self) -> Option<&PendingAnswer> {
        self.pending.as_ref()
    }

    /// The card that takes the screen: the newest not set aside.
    pub fn shown_card(&self) -> Option<&PriorityCard> {
        self.cards
            .iter()
            .find(|card| !self.set_aside.contains(&card.message))
    }

    /// Back to the call: the cards now waiting stay aside until a new one comes.
    pub fn set_aside(&mut self) {
        self.set_aside
            .extend(self.cards.iter().map(|card| card.message.clone()));
    }

    /// After every frame, with the cards now: new ones are announced (and
    /// bring back those set aside); an answer whose card went, answered
    /// elsewhere, is dropped.
    pub fn update(&mut self, cards: Vec<PriorityCard>) -> Vec<CommandAction> {
        let mut out = Vec::new();
        if self.closed {
            return out;
        }
        for card in cards.iter().rev() {
            if !self.announced.insert(card.message.clone()) {
                continue;
            }
            self.set_aside.clear();
            if card.ts > self.since {
                out.push(CommandAction::Announce {
                    id: format!("priority-{}", card.message),
                    text: card.announcement.clone(),
                });
            }
        }
        if let Some(pending) = &self.pending
            && !cards
                .iter()
                .any(|card| card.message == pending.card.message)
        {
            self.pending = None;
        }
        self.cards = cards;
        out
    }

    /// The voice loop's phase: the tick plays while the Master thinks, until
    /// the first word is read or Stop.
    pub fn phase(&mut self, phase: VoicePhase) -> Vec<CommandAction> {
        if phase.thinking() {
            if self.hushed || self.ticking || self.closed {
                return vec![];
            }
            self.ticking = true;
            return vec![CommandAction::Tick { on: true }];
        }
        self.hushed = false;
        self.untick()
    }

    fn untick(&mut self) -> Vec<CommandAction> {
        if !std::mem::take(&mut self.ticking) {
            return vec![];
        }
        vec![CommandAction::Tick { on: false }]
    }

    /// Stop ended the Master's turn: the tick stops until its next one.
    pub fn hush(&mut self) -> Vec<CommandAction> {
        self.hushed = true;
        self.untick()
    }

    /// A reading ended: a read-back's countdown starts.
    pub fn read(&mut self, id: &str) {
        if let Some(pending) = &mut self.pending
            && pending.read_id == id
        {
            pending.reading = false;
        }
    }

    /// A short utterance: what it does when it was a word that always works,
    /// none when it is for the Master. `master_busy`: the Master runs, or
    /// what was said is on its way to it.
    pub fn heard(
        &mut self,
        text: &str,
        looking_at: Option<&str>,
        master_busy: bool,
    ) -> Option<Vec<CommandAction>> {
        let heard = command::heard(text)?;
        Some(match heard.word {
            CommandWord::Mute => vec![CommandAction::Mute { on: true }],
            CommandWord::Unmute => vec![CommandAction::Mute { on: false }],
            CommandWord::Repeat => vec![CommandAction::Repeat],
            CommandWord::Stop => {
                let mut out = vec![CommandAction::StopReading];
                if master_busy {
                    out.extend(self.hush());
                    out.push(CommandAction::StopMaster);
                }
                out
            }
            CommandWord::End => vec![CommandAction::Leave],
            CommandWord::Cancel if self.pending.is_some() => self.cancel(true),
            CommandWord::Cancel => vec![CommandAction::Say {
                id: "nothing-to-cancel".to_owned(),
                text: "Nothing to cancel.".to_owned(),
            }],
            CommandWord::Allow | CommandWord::Deny => {
                self.by_voice(heard.word == CommandWord::Allow, &heard.rest, looking_at)
            }
        })
    }

    /// While muted nothing is sent, but "unmute" said on its own still lifts it.
    pub fn heard_while_muted(text: &str) -> bool {
        command::heard(text).is_some_and(|heard| heard.word == CommandWord::Unmute)
    }

    /// Approval cards, newest first.
    pub fn approvals(&self) -> Vec<PriorityCard> {
        self.cards
            .iter()
            .filter(|card| card.kind == CardKind::Approval)
            .cloned()
            .collect()
    }

    fn next(&mut self) -> u64 {
        self.said += 1;
        self.said
    }

    /// "allow" or "deny": the subject's answer is read back and goes after
    /// the cancel window; never an ambiguous one.
    fn by_voice(
        &mut self,
        allow: bool,
        named: &str,
        looking_at: Option<&str>,
    ) -> Vec<CommandAction> {
        let approvals = self.approvals();
        let pairs: Vec<(&str, &str)> = approvals
            .iter()
            .map(|card| (card.topic.as_str(), card.title.as_str()))
            .collect();
        let subject = command::subject(&pairs, looking_at, named);
        let Subject::One(at) = subject else {
            let id = match subject {
                Subject::None => "no-approval".to_owned(),
                _ => format!("ambiguous-{}", self.next()),
            };
            let text = command::unanswered_text(&approvals, &subject).unwrap_or_default();
            return vec![CommandAction::Say { id, text }];
        };
        let card = approvals[at].clone();
        if if allow { &card.allow } else { &card.deny }.is_none() {
            return vec![CommandAction::Say {
                id: "no-answer".to_owned(),
                text: no_button(&card, allow),
            }];
        }
        let read_id = format!("readback-{}-{}", card.message, self.next());
        let text = command::read_back(&card, allow);
        self.pending = Some(PendingAnswer {
            card,
            allow,
            left_ms: self.cancel_ms,
            total_ms: self.cancel_ms,
            reading: true,
            read_id: read_id.clone(),
        });
        vec![CommandAction::Say { id: read_id, text }]
    }

    /// The approval "allow" or "deny" would answer, pressed at once as its
    /// button is; else what to tell the owner instead.
    pub fn answer_subject(
        &mut self,
        allow: bool,
        looking_at: Option<&str>,
    ) -> Result<CommandAction, String> {
        let approvals = self.approvals();
        let pairs: Vec<(&str, &str)> = approvals
            .iter()
            .map(|card| (card.topic.as_str(), card.title.as_str()))
            .collect();
        let subject = command::subject(&pairs, looking_at, "");
        if let Subject::One(at) = subject {
            let card = approvals[at].clone();
            return self
                .answer(&card, allow)
                .ok_or_else(|| no_button(&card, allow));
        }
        Err(command::unanswered_text(&approvals, &subject).unwrap_or_default())
    }

    /// The countdown's step of `ms`: it waits while the read-back is read,
    /// and while the owner speaks (`heard`) or what they said is being
    /// matched. Once it runs out, the answer goes.
    pub fn step(&mut self, ms: f64, phase: VoicePhase, heard: bool) -> Vec<CommandAction> {
        let Some(pending) = &mut self.pending else {
            return vec![];
        };
        let held = pending.reading
            || phase == VoicePhase::Sending
            || (heard && matches!(phase, VoicePhase::Listening | VoicePhase::Waiting));
        if held {
            return vec![];
        }
        pending.left_ms = (pending.left_ms - ms).max(0.0);
        if pending.left_ms > 0.0 {
            return vec![];
        }
        let Some(pending) = self.pending.take() else {
            return vec![];
        };
        self.answer(&pending.card, pending.allow)
            .into_iter()
            .collect()
    }

    /// The card's own Allow or Deny, pressed from this device.
    pub fn answer(&mut self, card: &PriorityCard, allow: bool) -> Option<CommandAction> {
        let button = if allow { &card.allow } else { &card.deny }.clone()?;
        Some(self.press(card, button))
    }

    /// One of a question's one-press answers, or an approval's button: an
    /// answer on its way for the card goes with it.
    pub fn press(&mut self, card: &PriorityCard, button: command::CardButton) -> CommandAction {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.card.message == card.message)
        {
            self.pending = None;
        }
        CommandAction::Press {
            topic: card.topic.clone(),
            message: card.message.clone(),
            button,
        }
    }

    /// Stops the answer on its way; by voice, it says so.
    pub fn cancel(&mut self, spoken: bool) -> Vec<CommandAction> {
        let Some(pending) = self.pending.take() else {
            return vec![];
        };
        let mut out = Vec::new();
        if pending.reading {
            out.push(CommandAction::StopReading);
        }
        if spoken {
            out.push(CommandAction::Say {
                id: "cancelled".to_owned(),
                text: format!("Cancelled. {} still waits.", pending.card.title),
            });
        }
        out
    }
}

fn no_button(card: &PriorityCard, allow: bool) -> String {
    if allow {
        return format!(
            "Not all of {}’s request shows here. Open its chat to allow it.",
            card.title
        );
    }
    format!("{}'s dialog has no deny button.", card.title)
}
