//! Primitive wire aliases, message kinds, topic states, buttons, and media refs.

use serde::{Deserialize, Serialize};
use typeshare::typeshare;

/// Milliseconds since the Unix epoch.
pub type Millis = i64;
/// An event sequence number.
pub type Seq = u64;
/// A message revision: from the hub's clock-based IDs, so below 2^53.
pub type Rev = u64;
/// A JSON object another party defines: a voice provider's transport and events.
pub type JsonObject = serde_json::Map<String, serde_json::Value>;

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sender {
    Agent,
    Owner,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Image,
    /// A video, the agent's or the owner's: its one blob streams through `media`.
    Video,
    /// An agent's audio file: its one blob streams through `media`.
    Audio,
    /// The agent's reply read aloud: an in-memory blob, through `fetch`.
    Speech,
    Voice,
    Document,
    Album,
}

/// How a message's text is shown.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextFormat {
    Plain,
    Markdown,
    /// A question menu; `question` carries it as a card.
    Question,
    /// A running turn: `responses`.
    Progress,
    /// An agent's Progress as it was when created or replaced: `progress`.
    ProgressCard,
    /// A change of an agent's Progress: `progress_update`.
    ProgressUpdate,
    /// Literal text with `bold` ranges.
    Styled,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    Rejected,
}

/// What became of an owner prompt the agent accepted.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Receipt {
    /// Not yet in the agent's input.
    Waiting,
    /// The agent has it: it started a turn or joined the running one.
    Read,
    /// The agent will never read it; the owner may send it again.
    Dropped,
    /// The owner cancelled it before the agent had it: never sent.
    Cancelled,
}

/// What an agent is doing, from the router's leading status symbol.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TopicState {
    Approval,
    Question,
    Running,
    /// Its turn ended on its provider's usage limit; `limit_resets_ms` says
    /// when that resets, where known.
    Limited,
    Idle,
    /// Started, and its provider has yet to report anything.
    Starting,
    /// An idle manager with an agent beneath it, at any depth, still working;
    /// idle wherever a turn's end or what may be sent is decided.
    TeamWorking,
    Unknown,
    Exited,
}

impl TopicState {
    /// Its agent's own turn has ended: idle, or idle while its team works.
    pub fn turn_ended(self) -> bool {
        matches!(self, TopicState::Idle | TopicState::TeamWorking)
    }
}

/// A button that confirms something irreversible, or backs out; or a
/// question's Other / custom or note, which also makes the composer reply to
/// its card: the reply is that answer.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ButtonRole {
    Destructive,
    Cancel,
    Reply,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Button {
    pub text: String,
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ButtonRole>,
}

/// An attachment; `fetch` returns its bytes.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BlobRef {
    pub id: String,
    pub mime: String,
    pub size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// Seconds of a voice note or spoken reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    /// Milliseconds of a video or audio file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    /// A video's frames a second: its first video track's samples over
    /// their length, a variable rate's average, to three decimals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_rate: Option<f64>,
    /// A video's timed text tracks, in link order: each streams through
    /// `media` as WebVTT.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<Subtitle>,
}

/// A video's timed text track, kept as normalized WebVTT.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Subtitle {
    /// The kept copy, `m-` and 32 hex digits.
    pub id: String,
    /// The file as the agent named it.
    pub file_name: String,
    pub role: SubtitleRole,
    /// What clients call it: the link's text, the name's words, or the role.
    pub label: String,
    /// A language tag from the file's name, such as `en` or `pt-BR`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Its cues; 0 once the copy is gone.
    pub cues: u32,
}

/// What a track's text is, which says what a change to it means.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleRole {
    /// The voice-over's words: a changed line is voiced again.
    Narration,
    /// Text drawn on the frames.
    Onscreen,
    /// Captions.
    Subtitles,
}
