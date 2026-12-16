//! A voice call (docs/app-protocol.md, Voice conversation): the server's
//! session as the app follows it (`VoiceCallSession`), and the nudges of the
//! `elevenlabs-websocket` transport (`VoiceNudges`), the provider's way to speak
//! first. The app owns the transport, the audio and the timers; it tells the
//! session what happened and does what each call returns (`VoiceCallAction`), in
//! order. Wire values travel as JSON text. Times are seconds. As iOS did it.
use crate::models::AgentState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use vendetta_app_wire::{VoiceCall, VoiceCallEnd, VoiceCallPhase, VoiceCallStarted};

/// When the transport closes, the server's reason may follow this late.
pub const CLOSE_GRACE: f64 = 1.0;
/// How often the app ticks an open call.
pub const TICK: f64 = 0.1;
/// The orb follows a level once it moved this much.
const LEVEL_STEP: f32 = 0.02;
pub const NOT_STARTED: &str = "Vendetta didn't start the conversation.";
pub const NOT_CONNECTED: &str = "The voice conversation didn't connect.";

/// What the screen shows: the server's phase, with what this device hears and plays over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum VoiceCallStage {
    Starting,
    Connecting,
    Listening,
    Hearing,
    Thinking,
    Speaking,
    Muted,
    Ended,
}

/// What ending this way says; none for an ending the owner chose or heard.
/// `reason` is the server's (`VoiceCallEnd`), or `failed`.
pub fn ending_text(reason: &str) -> Option<&'static str> {
    match reason {
        "limit" => Some("The conversation reached its time limit."),
        "connection" => Some("The conversation's connection dropped."),
        "provider" => Some("The voice service ended the conversation."),
        "brain" => Some("The conversation's model stopped."),
        "refused" => Some("Vendetta refused the conversation."),
        "replaced" => Some("A new conversation took over."),
        _ => None,
    }
}

fn reason_name(reason: VoiceCallEnd) -> String {
    serde_json::to_value(reason)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// What the app does, in order, after a call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum VoiceCallAction {
    /// Sends `voice_start` (these fields, as JSON) as a request; then `started`.
    Request {
        fields: String,
    },
    /// Opens the transport module of `transport` with its fields (JSON); then `opened`.
    Open {
        transport: String,
        fields: String,
    },
    /// Sends a frame to Vendetta, as JSON.
    Send {
        frame: String,
    },
    /// Hands a provider event (JSON) to the open transport.
    Provider {
        event: String,
    },
    /// The transport's microphone.
    Mute {
        on: bool,
    },
    /// Lets the transport act on the call as it is now (`TransportView`).
    TickLink,
    /// Ticks the call every `TICK` from now.
    StartTicks,
    /// Calls `close_grace` after `CLOSE_GRACE`.
    CloseLater,
    /// Ends the transport.
    EndLink,
    Toast {
        text: String,
        error: bool,
    },
    /// The call ended: the app lets it go.
    Ended,
    /// Something the screen shows changed.
    Changed,
}

/// What the session shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct VoiceCallScreen {
    pub phase: VoiceCallStage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The agent talked to; none for the Master.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// That agent's state, as the server last said, by its wire name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Audio is playing.
    pub playing: bool,
    /// The owner is speaking.
    pub hearing: bool,
    /// A turn is open and unanswered.
    pub thinking: bool,
    pub muted: bool,
    /// Why it ended: the server's reason, or `failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ending: Option<String>,
    /// The owner's last words, as the provider heard them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// The voice's last words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spoken: Option<String>,
    /// Each barge-in, for tests.
    pub interruptions: u32,
    /// 0 to 1, for the orb: the voice while it speaks, the owner otherwise.
    pub level: f32,
}

enum Early {
    Voice(VoiceCall),
    Provider(Value),
}

pub struct VoiceCallSession {
    topic: Option<String>,
    transports: Vec<String>,
    session: Option<String>,
    agent: Option<String>,
    server: VoiceCallPhase,
    linked: bool,
    playing: bool,
    hearing: bool,
    muted: bool,
    ending: Option<String>,
    said: Option<String>,
    spoken: Option<String>,
    interruptions: u32,
    level: f32,
    early: Vec<Early>,
    out: Vec<VoiceCallAction>,
}

impl VoiceCallSession {
    /// About `topic`'s agent, the Master for none; `transports`: the kinds
    /// the app has modules for, most preferred first.
    pub fn new(topic: Option<String>, transports: Vec<String>) -> Self {
        VoiceCallSession {
            topic,
            transports,
            session: None,
            agent: None,
            server: VoiceCallPhase::Connecting,
            linked: false,
            playing: false,
            hearing: false,
            muted: false,
            ending: None,
            said: None,
            spoken: None,
            interruptions: 0,
            level: 0.0,
            early: Vec::new(),
            out: Vec::new(),
        }
    }

    fn done(&mut self) -> Vec<VoiceCallAction> {
        std::mem::take(&mut self.out)
    }

    pub fn phase(&self) -> VoiceCallStage {
        if self.ending.is_some() {
            VoiceCallStage::Ended
        } else if self.session.is_none() {
            VoiceCallStage::Starting
        } else if !self.linked || self.server == VoiceCallPhase::Connecting {
            VoiceCallStage::Connecting
        } else if self.playing {
            VoiceCallStage::Speaking
        } else if self.muted {
            VoiceCallStage::Muted
        } else if self.hearing {
            VoiceCallStage::Hearing
        } else if self.server == VoiceCallPhase::Thinking {
            VoiceCallStage::Thinking
        } else {
            VoiceCallStage::Listening
        }
    }

    pub fn view(&self) -> VoiceCallScreen {
        VoiceCallScreen {
            phase: self.phase(),
            session: self.session.clone(),
            topic: self.topic.clone(),
            agent: self.agent.clone(),
            playing: self.playing,
            hearing: self.hearing,
            thinking: self.server == VoiceCallPhase::Thinking,
            muted: self.muted,
            ending: self.ending.clone(),
            said: self.said.clone(),
            spoken: self.spoken.clone(),
            interruptions: self.interruptions,
            level: self.level,
        }
    }

    fn send(&mut self, kind: &str, mut fields: Map<String, Value>) {
        fields.insert("type".into(), kind.into());
        self.out.push(VoiceCallAction::Send {
            frame: Value::Object(fields).to_string(),
        });
    }

    fn session_fields(&self) -> Map<String, Value> {
        let mut fields = Map::new();
        fields.insert(
            "session".into(),
            self.session.clone().unwrap_or_default().into(),
        );
        fields
    }

    pub fn start(&mut self) -> Vec<VoiceCallAction> {
        let mut fields = json!({"type": "voice_start", "transports": self.transports});
        if let Some(topic) = &self.topic {
            fields["topic"] = topic.clone().into();
        }
        self.out.push(VoiceCallAction::Request {
            fields: fields.to_string(),
        });
        self.done()
    }

    /// The reply to `voice_start` (`VoiceCallStarted` as JSON), or why the
    /// request failed or may not have arrived.
    pub fn started(
        &mut self,
        reply: Option<String>,
        failure: Option<String>,
    ) -> Vec<VoiceCallAction> {
        if self.ending.is_some() {
            return self.done();
        }
        let Some(reply) = reply else {
            self.finish(
                "failed",
                Some(failure.unwrap_or_else(|| NOT_STARTED.into())),
            );
            return self.done();
        };
        let reply: Option<VoiceCallStarted> = serde_json::from_str(&reply).ok();
        let picked = reply.and_then(|r| {
            let transport = r.transport?;
            let kind = transport.get("kind")?.as_str()?.to_owned();
            self.transports
                .contains(&kind)
                .then_some((r.session?, kind, transport))
        });
        let Some((session, kind, transport)) = picked else {
            self.finish("failed", Some(NOT_STARTED.into()));
            return self.done();
        };
        self.session = Some(session);
        // Provider events stay held until the transport is open.
        let held = std::mem::take(&mut self.early);
        for early in held {
            match early {
                Early::Voice(event) => self.voice_in(event),
                provider => self.early.push(provider),
            }
        }
        if self.ending.is_none() {
            self.out.push(VoiceCallAction::Open {
                transport: kind,
                fields: Value::Object(transport.into_iter().collect()).to_string(),
            });
        }
        self.done()
    }

    /// The transport opened, or could not.
    pub fn opened(&mut self, ok: bool) -> Vec<VoiceCallAction> {
        if self.ending.is_some() {
            if ok {
                self.out.push(VoiceCallAction::EndLink);
            }
            return self.done();
        }
        if !ok {
            self.send("voice_stop", self.session_fields());
            self.finish("failed", Some(NOT_CONNECTED.into()));
            return self.done();
        }
        self.linked = true;
        self.out.push(VoiceCallAction::Mute { on: self.muted });
        for early in std::mem::take(&mut self.early) {
            if let Early::Provider(event) = early {
                self.out.push(VoiceCallAction::Provider {
                    event: event.to_string(),
                });
            }
        }
        self.out.push(VoiceCallAction::StartTicks);
        self.done()
    }

    /// A `voice` event (JSON); another session's is ignored. The first may be any phase.
    pub fn voice(&mut self, event: &str) -> Vec<VoiceCallAction> {
        // A reason this app does not know ends the call all the same, as `stopped`.
        let mut value: Value = serde_json::from_str(event).unwrap_or_default();
        if value
            .get("reason")
            .is_some_and(|r| serde_json::from_value::<VoiceCallEnd>(r.clone()).is_err())
        {
            value.as_object_mut().map(|o| o.remove("reason"));
        }
        if let Ok(event) = serde_json::from_value::<VoiceCall>(value) {
            if self.ending.is_none() {
                if self.session.is_none() {
                    self.early.push(Early::Voice(event));
                } else {
                    self.voice_in(event);
                }
            }
        }
        self.done()
    }

    fn voice_in(&mut self, event: VoiceCall) {
        if self.session.as_deref() != Some(event.session.as_str()) {
            return;
        }
        if event.phase == VoiceCallPhase::Ended {
            let reason = event.reason.unwrap_or(VoiceCallEnd::Stopped);
            return self.finish(&reason_name(reason), None);
        }
        self.server = event.phase;
        self.topic = event.topic.filter(|t| !t.is_empty());
        self.agent = event.agent.map(|a| {
            let state: AgentState =
                serde_json::from_value(serde_json::to_value(a).unwrap_or_default())
                    .unwrap_or(AgentState::Unknown);
            state.name().to_owned()
        });
        if self.linked {
            self.out.push(VoiceCallAction::TickLink);
        }
    }

    /// A `voice_provider` event (`session`, `event` as JSON), for the transport.
    pub fn provider(&mut self, session: &str, event: &str) -> Vec<VoiceCallAction> {
        let Ok(event) = serde_json::from_str::<Value>(event) else {
            return self.done();
        };
        if self.ending.is_some() || !event.is_object() {
            return self.done();
        }
        match &self.session {
            None => self.early.push(Early::Provider(event)),
            Some(own) if own != session => {}
            Some(_) if !self.linked => self.early.push(Early::Provider(event)),
            Some(_) => self.out.push(VoiceCallAction::Provider {
                event: event.to_string(),
            }),
        }
        self.done()
    }

    // MARK: What the transport says

    /// Audio started or stopped playing.
    pub fn speaking(&mut self, on: bool) -> Vec<VoiceCallAction> {
        self.playing = on;
        self.done()
    }

    /// The owner spoke over the voice: what was queued is gone.
    pub fn interrupted(&mut self) -> Vec<VoiceCallAction> {
        self.interruptions += 1;
        self.playing = false;
        self.done()
    }

    /// Words the provider heard (`owner`) or the voice spoke.
    pub fn transcript(&mut self, owner: bool, text: String) -> Vec<VoiceCallAction> {
        if owner {
            self.said = Some(text);
        } else {
            self.spoken = Some(text);
        }
        self.done()
    }

    /// The transport closed: the server's `voice` event says why, when it ended the call itself.
    pub fn closed(&mut self) -> Vec<VoiceCallAction> {
        if self.ending.is_none() {
            self.out.push(VoiceCallAction::CloseLater);
        }
        self.done()
    }

    pub fn close_grace(&mut self) -> Vec<VoiceCallAction> {
        if self.ending.is_none() {
            self.send("voice_stop", self.session_fields());
            self.finish("connection", None);
        }
        self.done()
    }

    /// The transport can't go on, saying why: the microphone is unavailable.
    pub fn failed(&mut self, message: String) -> Vec<VoiceCallAction> {
        if self.ending.is_none() {
            self.send("voice_stop", self.session_fields());
            self.finish("failed", Some(message));
        }
        self.done()
    }

    /// A client event (JSON) for the provider, as `voice_provider`.
    pub fn send_provider(&mut self, event: &str) -> Vec<VoiceCallAction> {
        if self.ending.is_none()
            && let Ok(event) = serde_json::from_str::<Value>(event)
        {
            let mut fields = self.session_fields();
            fields.insert("event".into(), event);
            self.send("voice_provider", fields);
        }
        self.done()
    }

    // MARK: The owner and the clock

    /// Follows the levels, then lets the transport act on them.
    /// `speaking`: the transport hears the owner now (`OwnerSpeech`).
    pub fn tick(&mut self, input: f32, output: f32, speaking: bool) -> Vec<VoiceCallAction> {
        if self.ending.is_some() || !self.linked {
            return self.done();
        }
        let level = if self.playing {
            output
        } else if self.muted {
            0.0
        } else {
            input
        };
        let mut changed = false;
        if (level - self.level).abs() > LEVEL_STEP {
            self.level = level;
            changed = true;
        }
        let hearing = !self.muted && speaking;
        if hearing != self.hearing {
            self.hearing = hearing;
            changed = true;
        }
        if changed {
            self.out.push(VoiceCallAction::Changed);
        }
        self.out.push(VoiceCallAction::TickLink);
        self.done()
    }

    /// Talks about another agent, or the Master for none.
    pub fn focus(&mut self, topic: Option<String>) -> Vec<VoiceCallAction> {
        if self.session.is_some() && self.ending.is_none() {
            let mut fields = self.session_fields();
            if let Some(topic) = topic {
                fields.insert("topic".into(), topic.into());
            }
            self.send("voice_focus", fields);
        }
        self.done()
    }

    /// Muted, the provider hears nothing; the voice still speaks.
    pub fn set_muted(&mut self, on: bool) -> Vec<VoiceCallAction> {
        self.muted = on;
        if self.linked {
            self.out.push(VoiceCallAction::Mute { on });
        }
        if on {
            self.hearing = false;
        }
        self.done()
    }

    /// The owner ends it.
    pub fn stop(&mut self) -> Vec<VoiceCallAction> {
        if self.ending.is_none() {
            if self.session.is_some() {
                self.send("voice_stop", self.session_fields());
            }
            self.finish("stopped", None);
        }
        self.done()
    }

    /// The app's connection dropped, which ended the call on the server.
    pub fn dropped(&mut self) -> Vec<VoiceCallAction> {
        if self.session.is_some() {
            self.finish("connection", None);
        }
        self.done()
    }

    fn finish(&mut self, reason: &str, message: Option<String>) {
        if self.ending.is_some() {
            return;
        }
        self.ending = Some(reason.to_owned());
        self.playing = false;
        self.hearing = false;
        self.level = 0.0;
        if std::mem::take(&mut self.linked) {
            self.out.push(VoiceCallAction::EndLink);
        }
        if let Some(text) = message.or_else(|| ending_text(reason).map(str::to_owned)) {
            self.out.push(VoiceCallAction::Toast {
                text,
                error: reason != "limit",
            });
        }
        self.out.push(VoiceCallAction::Ended);
    }
}

// MARK: VoiceNudges

/// A nudge waits for this much quiet on both sides; a continuation's only for its piece to end.
pub const NUDGE_QUIET: f64 = 0.5;
/// A nudge older than this is dropped.
pub const NUDGE_MAX_AGE: f64 = 30.0;
/// After a turn (the owner's or a nudge's), a nudge waits for its answer to start, or this long.
pub const NUDGE_ANSWER: f64 = 6.0;

/// The text a nudge sends: `⟦vt NONCE⟧`.
pub fn nudge_text(nonce: &str) -> String {
    format!("⟦vt {nonce}⟧")
}

fn valid_nonce(nonce: &str) -> bool {
    nonce.len() == 32
        && nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A transcript of a nudge, which nobody said.
pub fn is_nudge(text: &str) -> bool {
    text.match_indices("⟦vt ").any(|(at, open)| {
        let rest = &text[at + open.len()..];
        rest.get(..32).is_some_and(valid_nonce) && rest[32..].starts_with('⟧')
    })
}

/// What the transport's tick does with the nudges.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct VoiceNudgeTick {
    /// Sends this nonce's nudge to the provider (`nudge_text`), and tells
    /// Vendetta: `{"kind": "nudged", "nonce": …}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send: Option<String>,
    /// The nudges held changed.
    pub changed: bool,
}

/// The provider's nudges, held until both sides are quiet and no turn waits
/// for its answer: a nudge sent then never takes a turn's place.
#[derive(Clone, Debug, Default)]
pub struct VoiceNudges {
    held: Vec<(String, f64, bool)>,
    playing: bool,
    quiet_since: Option<f64>,
    /// A turn waits for its answer until then; 0 once it started.
    answer_by: f64,
    /// Every nudge sent, in order, for tests.
    pub nudged: Vec<String>,
}

impl VoiceNudges {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn held(&self) -> u32 {
        self.held.len() as u32
    }

    /// A provider event from `voice_provider`, as JSON, at `now`.
    pub fn event(&mut self, event: &str, now: f64) {
        let Ok(event) = serde_json::from_str::<Value>(event) else {
            return;
        };
        match event["kind"].as_str() {
            // The last turn closed without a word: no answer to wait for.
            Some("unanswered") => self.answer_by = 0.0,
            Some("nudge") => {
                let Some(nonce) = event["nonce"].as_str().filter(|n| valid_nonce(n)) else {
                    return;
                };
                let continues = event["continue"].as_bool() == Some(true);
                // A held nonce again, marked: it became a continuation.
                if let Some(held) = self.held.iter_mut().find(|(n, ..)| n == nonce) {
                    held.2 |= continues;
                } else {
                    self.held.push((nonce.to_owned(), now, continues));
                }
            }
            _ => {}
        }
    }

    /// The voice started or stopped playing.
    pub fn playing(&mut self, on: bool) {
        self.playing = on;
        // The answer is playing: the next nudge may follow once it ends.
        if on {
            self.answer_by = 0.0;
        }
    }

    /// The owner spoke over the voice.
    pub fn interrupted(&mut self) {
        self.playing = false;
    }

    /// Words the provider heard (`owner`) or the voice spoke; false for a
    /// nudge's own, which nobody said and which goes no further.
    pub fn transcript(&mut self, owner: bool, text: &str, now: f64) -> bool {
        if !owner {
            self.answer_by = 0.0;
            return true;
        }
        if is_nudge(text) {
            return false;
        }
        // The owner's turn waits for its answer: a nudge now would take its place.
        self.answer_by = now + NUDGE_ANSWER;
        true
    }

    /// Sends a held nudge once both sides were quiet long enough and no turn
    /// waits. `ready`: the transport can send.
    pub fn tick(
        &mut self,
        now: f64,
        playing: bool,
        hearing: bool,
        thinking: bool,
        ready: bool,
    ) -> VoiceNudgeTick {
        let before = self.held.len();
        self.held.retain(|(_, at, _)| now - at <= NUDGE_MAX_AGE);
        let mut tick = VoiceNudgeTick {
            send: None,
            changed: self.held.len() != before,
        };
        // Thinking is a turn being answered: a nudge would replace it.
        if self.playing || playing || hearing || thinking {
            self.quiet_since = None;
            return tick;
        }
        let since = *self.quiet_since.get_or_insert(now);
        let Some((_, _, continues)) = self.held.first() else {
            return tick;
        };
        let quiet = if *continues { 0.0 } else { NUDGE_QUIET };
        // A hair under, so ticks summed in floating point still reach it.
        if !ready || now - since < quiet - 0.001 || now < self.answer_by {
            return tick;
        }
        let (nonce, ..) = self.held.remove(0);
        self.nudged.push(nonce.clone());
        self.answer_by = now + NUDGE_ANSWER;
        self.quiet_since = None;
        tick.send = Some(nonce);
        tick.changed = true;
        tick
    }

    pub fn clear(&mut self) {
        self.held.clear();
    }
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod tests;
