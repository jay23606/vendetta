//! The app protocol's wire types (docs/app-protocol.md). Items marked
//! `#[typeshare]` generate the web client's `web/src/kit/wire.ts` and the iOS
//! kit's `Wire.swift`; `wire_types_are_current` fails while those are stale.
//!
//! The server derives what clients show (clean titles, question cards, plans,
//! button roles, links, and history match keys), so clients only render.
use serde::{Deserialize, Serialize};
use typeshare::typeshare;

pub mod frames;
pub mod live;
pub mod names;
pub mod people;
pub mod schema;
pub mod ui;
pub mod workers;

pub use frames::*;
pub use people::*;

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

/// What a cue mark suggests doing to its cue.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CueEdit {
    /// Its text becomes `suggest`.
    Change,
    /// It goes.
    Remove,
    /// A new cue with `suggest` follows cue `cue`, from `at_ms`.
    Add,
}

/// The owner's note on a place in a photo, video, or audio file: a region of a
/// photo, a frame (`at_ms`) or segment (`start_ms`..`end_ms`) of a video,
/// optionally with a region on it, or a time or segment of an audio file, with
/// no region; or a cue of a video's track (`track`, `cue`), with a suggested
/// change to it (`cue_edit`, `suggest`) or a note alone. Coordinates are 0..1 of the image as displayed, from
/// its top left.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Mark {
    /// Its shown order, 1 to N across the message.
    pub number: u32,
    /// The blob it marks: on a stored message, the server's `m-` copy.
    pub blob: String,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<MarkRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<MarkStroke>,
    /// The subtitle track of `blob` a cue mark is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<String>,
    /// Its cue's number in the track, from 1; for an added cue, the cue it
    /// follows (0 before the first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue_edit: Option<CueEdit>,
    /// The owner's wording for a changed or added cue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest: Option<String>,
}

/// The owner's note on a plugin page's node (docs/app-protocol.md, "Page
/// marks"): a line or range of its `lines`, from 0, or the node itself.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PageMark {
    pub number: u32,
    pub plugin: String,
    pub page: String,
    pub node: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    pub note: String,
}

/// A page mark as a message shows it: what it is on, in the plugin's words.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PageMarkShown {
    pub number: u32,
    pub plugin: String,
    pub page: String,
    pub item: String,
    /// The lines' labels, such as `new 42 to new 44`; absent for the node.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#where: Option<String>,
    pub note: String,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MarkRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A freehand highlight: `width` is a fraction of the image's width.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MarkStroke {
    pub width: f64,
    pub points: Vec<[f64; 2]>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct QuestionOption {
    pub number: u32,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub recommended: bool,
    pub selected: bool,
    /// The button data that picks this option.
    pub data: String,
}

/// One page of a native question menu.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Question {
    /// The page's place among several questions; absent on the review page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    /// The review page lists every answer before submitting.
    pub review: bool,
    pub prompt: String,
    pub multi: bool,
    /// No options: the answer is typed.
    pub freeform: bool,
    pub options: Vec<QuestionOption>,
    /// Custom, note, done, back, submit, and cancel, in that order.
    pub actions: Vec<Button>,
    /// The custom answer and note given so far.
    pub extras: Vec<String>,
    /// Picking an option answers at once.
    pub submits_on_pick: bool,
    /// The menu takes no more answers: answered, cancelled, or resolved in the
    /// agent's terminal. Its buttons are gone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
    /// How it can be answered from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answerable: Option<Answerable>,
}

/// How an approval or question can be answered from here, and why not.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answerable {
    pub by: AnswerBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<UnanswerableReason>,
}

impl Answerable {
    pub const NOW: Self = Self {
        by: AnswerBy::Now,
        reason: None,
    };

    pub fn message(reason: UnanswerableReason) -> Self {
        Self {
            by: AnswerBy::Message,
            reason: Some(reason),
        }
    }

    pub fn no_longer(reason: UnanswerableReason) -> Self {
        Self {
            by: AnswerBy::NoLonger,
            reason: Some(reason),
        }
    }
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnswerBy {
    /// In the agent's live session: its buttons, or a reply to the card.
    Now,
    /// Only by sending a message: the agent exited, and a message resumes
    /// its conversation.
    Message,
    /// Not at all any more.
    NoLonger,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnanswerableReason {
    /// The agent exited.
    Exited,
    /// Another process took the conversation over.
    Restarted,
    /// Vendetta restarted and lost it; one still open is asked again.
    VendettaRestarted,
    /// It closed or changed in the agent's terminal.
    Closed,
    /// It was answered already.
    Answered,
    /// Vendetta cannot reach the agent's live session.
    Unreachable,
}

/// What the owner answered to an agent's question, once the agent took it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answered {
    /// Cancelled instead of answered.
    pub cancelled: bool,
    pub items: Vec<AnsweredItem>,
}

/// One question of an answer, as asked, with what was picked or typed.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnsweredItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    pub question: String,
    /// The options picked, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    Active,
    Done,
    Blocked,
    Abandoned,
}

/// How the owner's answer to a permission dialog ended.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// Allowed once: the agent makes the call again, which then runs.
    Allowed,
    Denied,
    /// Closed without an answer from here: in the terminal, or it went away.
    Closed,
}

/// A provider's permission dialog, on the message holding its Allow and
/// Deny buttons: the call it asks about, and how it ended.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    /// The tool, as the provider names it: `Bash`, `Edit`.
    pub tool: String,
    /// What the call is for, in the agent's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The command, URL, pattern, or other argument it acts on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The file an edit, write, or read touches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The text an edit replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    /// An edit's replacement, or what a write puts in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<String>,
    /// Why the provider asks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Absent while the dialog is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ApprovalDecision>,
    /// How it can be answered from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answerable: Option<Answerable>,
}

/// What a secret request asks for: to read items, to save a new one, a
/// value the owner types, or to confirm config's secrets or what agents may
/// do in the owner's place.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SecretAccess {
    Read,
    Save,
    Ask,
    Confirm,
}

/// Text the owner typed for a secret ask: serialized as itself, its `Debug`
/// only its length, so it never reaches a log through `{:?}`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct SecretText(pub String);

impl std::fmt::Debug for SecretText {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "SecretText({} bytes)", self.0.len())
    }
}

/// What an ask wants the owner to type.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretAsk {
    /// The agent's words, such as "GitHub 2FA code": shown as its own.
    pub label: String,
    /// The page a browser tool types it into, `https://HOST`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// One change a config confirmation applies, in the server's words.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretChange {
    pub title: String,
    pub detail: String,
}

/// What a confirmation applies: config's secrets, or what agents may do in
/// the owner's place.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretConfirm {
    /// What the card names after "asks you to confirm", in the server's words.
    pub title: String,
    pub changes: Vec<SecretChange>,
    /// An owner-only command an agent asked to run: the card says so, and allowing
    /// it is "Allowed", not "Confirmed".
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub command: bool,
}

/// How long the owner's yes lasts.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SecretScope {
    /// The requesting conversation, across resumes, until deleted (7 days at most).
    Session,
    /// The one call.
    Once,
    /// Every agent of its project, for the time its choice's label names.
    Project,
    /// Every agent of its project, until the owner removes it in Settings.
    Always,
}

/// The agent that asks.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretRequester {
    /// The agent's title.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The container sandbox the agent runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
    /// The person whose agent it is, for a vault the admin shares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
}

/// An item a read asks for, as its password manager describes it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretItem {
    /// `SCHEME://VAULT/ITEM/FIELD`.
    pub reference: String,
    /// The password manager as the owner knows it: "Proton Pass".
    pub provider: String,
    pub vault: String,
    pub title: String,
    /// `login`, `note`, `card`, `ssh_key`, `custom`, or the provider's own.
    pub kind: String,
    pub field: String,
}

/// A vault a save may go to.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretVault {
    pub id: String,
    pub name: String,
}

/// What a save writes, and where.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretSave {
    pub provider: String,
    /// The new item's title.
    pub title: String,
    /// The fields it writes, by name, such as `password`.
    pub fields: Vec<String>,
    /// The vault the agent named, by ID: the picker's first choice.
    pub vault: String,
    /// The vaults the owner may pick, the agent's first.
    pub vaults: Vec<SecretVault>,
}

/// One way to allow, as a button.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretChoice {
    pub scope: SecretScope,
    /// As the server words it: "This session", "Once", "Project, 8 h", "Always".
    pub label: String,
    pub data: String,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SecretState {
    Allowed,
    Denied,
    /// Undecided for 10 minutes.
    Expired,
    /// Decided elsewhere, in a way this card cannot tell, or ended undecided
    /// (the worker restarted).
    Closed,
}

/// How a secret request ended.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretDecision {
    pub state: SecretState,
    /// An allowed request's scope, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<SecretScope>,
    /// The vault an allowed save went to, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<String>,
}

/// An agent's request for a password manager's secret, on the message
/// holding its buttons. Never a value.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretCard {
    /// The worker's request ID.
    pub request: String,
    pub access: SecretAccess,
    pub requester: SecretRequester,
    /// What a read asks for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<SecretItem>,
    /// What a save writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<SecretSave>,
    /// What an ask wants typed: its choice's press carries `value`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<SecretAsk>,
    /// What a confirmation applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<SecretConfirm>,
    /// The agent's words, untrusted: shown as plain text, marked as its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The command it will run, cut to 200 characters; the agent's words too.
    /// Only while open: the settling edit drops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// When it expires undecided.
    pub expires_ms: Millis,
    /// The ways to allow, the first the default.
    pub choices: Vec<SecretChoice>,
    /// Deny's button.
    pub deny: String,
    /// Absent while open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<SecretDecision>,
}

/// An agent's plan as the strip and the card show it: its Progress.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    /// New when a plan is created or replaced.
    pub id: String,
    /// Grows with each change of this plan.
    pub rev: Rev,
    pub summary: ProgressSummary,
    pub phases: Vec<ProgressPhase>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressSummary {
    pub done: u32,
    /// Every item but abandoned ones.
    pub total: u32,
    pub active: u32,
    pub pending: u32,
    pub blocked: u32,
    pub abandoned: u32,
    /// The first item in progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<ProgressItem>,
    /// The first pending item after `now`, else the first pending one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<ProgressItem>,
    /// The last done item, in list order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_done: Option<ProgressItem>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressPhase {
    pub name: String,
    pub items: Vec<ProgressItem>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressItem {
    /// Stable within its plan while the item continues.
    pub id: String,
    pub text: String,
    pub status: PlanStatus,
    /// Who does it: the reference as `refs` lists one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Ref>,
    /// The change holding its work: `vendetta://page/diff/change-ID`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProgressChangeKind {
    Added,
    Removed,
    Pending,
    Started,
    Done,
    Blocked,
    Abandoned,
}

/// One change, as a short update shows it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressChange {
    pub kind: ProgressChangeKind,
    /// The item as it is now; as it was, for `removed`.
    pub item: ProgressItem,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressUpdate {
    /// The plan it changed.
    pub plan: String,
    /// In list order: status changes and additions, then removals.
    pub changes: Vec<ProgressChange>,
    /// After the change.
    pub done: u32,
    pub total: u32,
}

/// A chat's Progress: one per chat with a plan in the snapshot's `progress`,
/// and the `agent_progress` event.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentProgress {
    pub topic: String,
    /// Absent when the plan was cleared or its conversation changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}

/// On an owner message that replied to an item of the agent's Progress.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressItemRef {
    pub plan: String,
    pub item: String,
    /// The item's text when the owner replied.
    pub text: String,
}

/// The Progress item a `send` replies to: the plan's `id` and the item's.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgressItemTarget {
    pub plan: String,
    pub item: String,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Message {
    pub id: String,
    /// Absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub from: Sender,
    pub ts: Millis,
    pub kind: Kind,
    pub text: String,
    pub format: TextFormat,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bold: Vec<[u32; 2]>,
    /// Each separate agent response of a running turn, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responses: Vec<String>,
    /// Which `responses` are the agent's thinking, by index, ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking: Vec<u32>,
    /// The code changes a running turn's tool calls make, live and in
    /// memory only: each `key` is the one the tool line of a `responses`
    /// entry carries ([`EDIT_MARK`]). Never sent to a device that turned live
    /// diffs off, never stored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<LiveEdit>,
    /// The page with the turn's full uncommitted changes, `vendetta://page/diff/work-ID`,
    /// where the agent has a change to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits_link: Option<String>,
    /// A `progress_card`'s plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
    /// A `progress_update`'s change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_update: Option<ProgressUpdate>,
    /// The Progress item an owner message replied to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_item: Option<ProgressItemRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Vec<Button>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<Question>,
    /// The answer the agent took, on its receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered: Option<Answered>,
    /// A permission dialog, on the message holding its buttons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// A request for a secret, on the message holding its buttons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretCard>,
    /// The agent waits for a typed reply to this message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply_prompt: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blobs: Vec<BlobRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// Why the worker refused this owner message, on a `rejected` outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Whether the agent has read an accepted owner prompt; absent when
    /// untracked or unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Receipt>,
    /// While it waits, the owner may cancel it: `press` with `data: "n:cancel"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancellable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<Millis>,
    /// What an owner voice note said, once transcribed and submitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    /// The owner interrupted the agent's turn from the app after this message, the chat's newest then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// Read back from the agent's transcript: never unread, and a live copy wins.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub history: bool,
    /// A worker's note, such as an agent reloaded for new tools, or anything
    /// a muted agent's chat gets but an approval: a message that never
    /// pushes, counts as unread, or badges.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    /// A manager's reply to a team update it did not flag, while its updates
    /// are quiet: `quiet` too. Clients fold each run of these, with the team
    /// updates that started them, into one row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub routine: bool,
    /// Web links in the text, in order and without repeats.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// Content keys: a history message sharing one with a live message is
    /// the same message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same: Vec<String>,
    /// An agent's alert: clients play this sound when the message arrives
    /// live, even with notifications muted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<AlertSound>,
    /// The title of the page an owner message was sent from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// An agent's timer: a countdown to an alert, edited when it rings or
    /// is cancelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timer: Option<Timer>,
    /// The reply's reference anchor, on the first message of each agent final
    /// reply: what `vendetta://conversation/HASH/reply/ANCHOR` names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// The `vendetta://conversation/…` links in the text, in order and
    /// without repeats.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<Ref>,
    /// Who sent an owner-side message the owner did not; absent when the
    /// owner sent it, or it is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    /// The message's revision: 0 when sent, greater with each change, and
    /// greater across restarts. A `progress` event applies to the revision
    /// it names as its `base`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rev: Rev,
    /// The owner's marks on the media of the message replied to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    /// The media `marks` name, in first-mark order: drawn with the marks,
    /// never in the gallery.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marked: Vec<BlobRef>,
    /// The owner's voice in a marked send: one per spoken mark note, and one
    /// without `mark` for the message's own text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spoken: Vec<Spoken>,
    /// The owner's marks on lines of plugin pages, such as a diff.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_marks: Vec<PageMarkShown>,
    /// A note between the people of a shared chat, never the agent's: who
    /// wrote it and whom it mentions. Its message is `from` `owner`, with no
    /// delivery, receipt, or Resend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Note>,
}

/// A note between the people of a shared chat.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Note {
    pub by: NotePerson,
    pub mentions: Vec<NotePerson>,
}

/// A person of a shared chat: their name on this host, what a note's
/// `mentions` name, and their display name.
#[typeshare]
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct NotePerson {
    pub name: String,
    pub display_name: String,
    /// This person, on a note's `by` or `mentions`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub me: bool,
}

/// A spoken note on a marked send, or its spoken text.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Spoken {
    /// The mark it is the note of; absent for the message's own text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<u32>,
    /// The recording, live only: `fetch` serves it until the plugin restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob: Option<BlobRef>,
    /// What it said, once transcribed and sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
}

fn is_zero(value: &Rev) -> bool {
    *value == 0
}

/// A running turn's change that only touches its end, sent instead of a full
/// `edit`: the responses from `from` on are replaced by `responses`, with
/// their content keys in `same`. It applies to a held copy whose `rev` is
/// `base` and makes it `rev`; any other copy asks for the message with
/// `get_message`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProgressDelta {
    /// Absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub id: String,
    pub base: Rev,
    pub rev: Rev,
    /// The index of the first response replaced; the count when only appending.
    pub from: u32,
    pub responses: Vec<String>,
    /// The content keys of `responses`, one each.
    pub same: Vec<String>,
    /// Every response that is thinking, by index, ascending.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking: Vec<u32>,
    /// The message's web links and references after the change, in full.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<Ref>,
    /// The live edits that are new or changed, each replacing the held one
    /// with its `key`; an update with no `files` changes only its status.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<LiveEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits_link: Option<String>,
    pub edited: Millis,
}

/// Whether a chat's history could be read (`Topic::history`).
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TopicHistory {
    /// The read failed; the server reads it again later, or now at `retry_history`.
    Failed,
    /// The owner asked to read it again; it ends read (absent) or `failed`.
    Retrying,
}

/// The owner's Retry on a chat whose `history` is `failed`: the server reads
/// its history again at once. No reply; the topic's `history` says how it went.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RetryHistory {
    pub topic: String,
}

/// A client's request for a message's current copy, when a `progress` event
/// does not apply to the copy it holds.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct GetMessage {
    /// Absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub id: String,
}

/// The reply to `get_message`, to that connection alone and without `seq`:
/// the message as it is now, absent when the server no longer holds it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MessageCopy {
    /// Absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<Message>,
}

/// Who sent an owner-side message in the owner's place, or what sounded a
/// root-chat alert or timer (`plugin` or `process`).
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub kind: OriginKind,
    /// What to call the sender: "Team update", the sending agent's title,
    /// or the schedule's ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The sending agent's chat, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// For a `person`: what of theirs sent it, as their worker says; shown,
    /// never trusted for rights.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<OriginVia>,
}

/// What of a person's sent a prompt: their app or terminal, dictation, a
/// schedule, or one of their agents, named.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OriginVia {
    pub kind: OriginViaKind,
    /// The agent's title, for `agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OriginViaKind {
    App,
    Terminal,
    Agent,
    Dictation,
    Schedule,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    /// Another agent, through `vendetta agent send`.
    Agent,
    /// Vendetta itself: a manager's brief and its team's updates.
    Worker,
    /// A schedule's run.
    Schedule,
    /// The owner's dictation.
    Dictation,
    /// Another person a share lets prompt (docs/protocol.md, "People and shares"):
    /// `name` is their display name.
    Person,
    /// A plugin (`plugin_prompt`): `name` is its label, such as "Changes".
    /// On a root-chat alert or timer: the plugin that sounded it, `name` its name.
    Plugin,
    /// On a root-chat alert or timer: the process that sounded it, `name` its
    /// systemd unit or program.
    Process,
}

/// A link to another agent's chat, or to one final reply in it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Ref {
    /// The link as the text has it.
    pub link: String,
    /// The app chat of that conversation, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// The reply's anchor, for a link to one reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
}

/// A countdown an agent set: the alert it ends with sounds at `ends_ms`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timer {
    /// The alert's ID, which `timer` requests name.
    pub id: String,
    pub ends_ms: Millis,
    pub state: TimerState,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimerState {
    Running,
    Done,
    Cancelled,
}

/// The sounds an agent's alert can make.
#[typeshare]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AlertSound {
    #[default]
    Ping,
    Chime,
    Bell,
    Alarm,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// A project another person shares: their display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_by: Option<String>,
    /// A project another person shares: whether their worker answers, from
    /// its chats or, with none yet, from the share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_state: Option<PeerState>,
    /// The project's sandbox, when it is a sandbox project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<AgentSandbox>,
    /// The project record this group is (`agents projects`' `id`), by which
    /// groups are keyed; absent for another person's shared project, whose
    /// ids are theirs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

/// Whether another person's worker answers.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PeerState {
    Linked,
    /// What it shows is the last it reported, and it takes no input.
    Unreachable,
}

/// A project another person shares with this one, in full.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SharedFrom {
    /// The sharer's display name.
    pub by: String,
    pub state: PeerState,
}

/// Someone this person shares the project with.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ShareTo {
    pub id: String,
    /// Their display name.
    pub name: String,
}

/// Where a settings row's value comes from: a settings page's `toggle_row`
/// bound to a config key carries it as `source` (docs/dev/plugin-ui-settings.md,
/// "Where a value comes from"). `default`: neither layer sets it; `coordinator`:
/// the coordinator's shared layer ("From coordinator"); `here`: this worker's
/// config.toml ("Set here"). On the coordinator's own Settings, `coordinator`
/// is the shared layer every worker takes.
#[typeshare]
#[derive(
    Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    #[default]
    Default,
    Coordinator,
    Here,
}

/// A settings row's action on a shared value: `override_here` copies it into
/// this worker's config.toml; `reset_to_shared` removes this worker's own, so
/// the shared value applies. Each is `{action, args: {key}}`, `key` the row's
/// dotted config key.
pub const OVERRIDE_HERE: &str = "override_here";
pub const RESET_TO_SHARED: &str = "reset_to_shared";

/// Where a Claude login comes from: this worker's own, or the coordinator's.
#[typeshare]
#[derive(
    Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LoginSource {
    #[default]
    Own,
    Coordinator,
}

/// A provider whose login an agent runs on: its harness's own, or the
/// coordinator's through its proxy (#370).
#[typeshare]
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LoginProvider {
    /// Anthropic's Claude login.
    Claude,
    /// The ChatGPT login Codex uses.
    Codex,
    /// The Google login Antigravity uses.
    Google,
    /// The harness's own login or provider config (its `/login`): its
    /// source is always `own`.
    Native,
}

impl LoginProvider {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Google, Self::Native];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Google => "google",
            Self::Native => "native",
        }
    }

    /// How the apps name it: "Claude", "Codex", "Google"; the harness's
    /// own is named with its harness.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Google => "Google",
            Self::Native => "Its own login",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.name() == text)
    }
}

/// A login: a provider and where it comes from. `agents create`'s
/// `login` (the one a new agent starts on), a running agent's `login` and
/// `logins` in `agents info`.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AgentLogin {
    pub provider: LoginProvider,
    pub source: LoginSource,
}

/// A login a new agent of a harness can start on here, as the Login row
/// names it ("Claude · This worker").
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LaunchLogin {
    pub provider: LoginProvider,
    pub source: LoginSource,
    pub label: String,
}

/// What placement rules deny one harness on one place (`options.placement`).
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PlacementVerdict {
    /// Set: the harness may not start there, saying why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The logins it may not start on there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logins: Vec<DeniedLogin>,
    /// What a start there takes when it differs from the harness's
    /// `default_login`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_login: Option<AgentLogin>,
}

/// A login a placement rule denies, and why.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeniedLogin {
    pub provider: LoginProvider,
    pub source: LoginSource,
    pub reason: String,
}

/// Whether a project sandbox can be reached (docs/sandboxes.md).
#[typeshare]
#[derive(
    Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SandboxState {
    #[default]
    Running,
    /// Its container is stopped: its conversations are exited until resumed.
    Stopped,
    /// Its container runs but Vendetta cannot reach it: the state shown is the
    /// last one reported, and the agent takes no input until it is back.
    Unreachable,
    /// The container runtime cannot be used.
    Unavailable,
    /// Its container is being made again on a new image, its volumes kept.
    Updating,
}

/// The `vendetta.toml` that declares an agent: always running, paused by a
/// stop, failed after a crash loop until the owner starts it; one whose file
/// lets it stop while idle is idle-stopped until something prompts it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Declared {
    /// The project folder.
    pub folder: String,
    /// Its id in the file.
    pub id: String,
    pub paused: bool,
    /// Stopped while idle: a prompt, schedule, or team update starts it.
    pub idle_stopped: bool,
    /// Why it failed: `crash_loop` or `start_uncertain`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// A project's `vendetta.toml`, as `project_files` lists it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectFile {
    pub folder: String,
    pub project: String,
    /// The file's content hash, which `trust_project` and
    /// `approve_project_item` take back as what the owner was shown.
    #[serde(default)]
    pub hash: String,
    pub state: ProjectFileState,
    /// Whether its folder is trusted. A file that does not check is
    /// `untrusted` with an `error` in an untrusted folder, which nobody can
    /// trust until it checks, and `invalid` in a trusted one, which the owner
    /// can untrust; `missing` is always trusted. Offer Trust only when it is
    /// false and there is no `error`, and Untrust only when it is true.
    #[serde(default)]
    pub trusted: bool,
    /// Why it is invalid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Its agents; the overview leaves them out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<DeclaredAgent>,
    /// Its schedules: the file's as `hash` names it when it checks, else
    /// those in effect.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<FileSchedule>,
    /// Agents and schedules added to the trusted file since it was trusted:
    /// none runs until the owner approves it (`approve_project_item`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<PendingItem>,
}

/// An agent or schedule a trusted project file added, waiting for approval.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PendingItem {
    /// `agent` or `schedule`.
    pub kind: String,
    pub id: String,
    /// What approving it starts: the agent, or the schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<DeclaredAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<FileSchedule>,
}

/// A schedule a project file declares: when it runs and what it starts,
/// never its prompt.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FileSchedule {
    /// Its id in the file.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    /// The declared agent it prompts; absent when it starts `provider` in
    /// `cwd`, new each run or, with `reuse`, its first run's conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub provider: String,
    #[serde(default)]
    pub reuse: bool,
    /// The folder it starts in, absolute: the file's `cwd` resolved inside
    /// the project folder. Absent when it prompts a declared agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFileState {
    /// Waiting for the owner to trust its folder: nothing in it runs.
    Untrusted,
    /// It does not check: nothing changed from it.
    Invalid,
    /// Trusted, but gone or empty, as a branch switch leaves it: what it
    /// declared runs on as it was.
    Missing,
    Trusted,
}

/// One agent a project file declares.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeclaredAgent {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: DeclaredState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_key: Option<String>,
    /// The id of its declared manager in the same file; absent at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// It leads a team.
    #[serde(default)]
    pub manages: bool,
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeclaredState {
    Running,
    Starting,
    /// Waiting to start, or to start again after an exit.
    Waiting,
    /// The owner stopped it; `start_declared` starts it.
    Paused,
    /// Stopped while idle, as its file allows: a prompt, schedule, or team
    /// update starts it, as does `start_declared`.
    IdleStopped,
    /// It kept exiting, or its start is uncertain; `start_declared` starts it.
    Failed,
    /// An old conversation left running unmanaged after its file changed.
    Superseded,
    /// Added to a trusted file since it was trusted: waits for the owner.
    AwaitingApproval,
    /// Its folder is not trusted.
    Untrusted,
}

/// The worker of the coordinator an agent runs on, when it is another's.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TopicWorker {
    pub id: String,
    pub name: String,
}

/// The project sandbox an agent runs in; absent for the host's own.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AgentSandbox {
    pub name: String,
    pub state: SandboxState,
}

/// Why the worker refused a request about a project sandbox, before
/// anything reached it: `send_failed` and `*_result` carry it as `reason`
/// beside a `message` for people.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub enum Refusal {
    #[serde(rename = "sandbox_stopped")]
    Stopped,
    #[serde(rename = "sandbox_unreachable")]
    Unreachable,
    #[serde(rename = "sandbox_unavailable")]
    Unavailable,
    #[serde(rename = "sandbox_unsupported")]
    Unsupported,
    /// Too many calls into the sandbox at once: nothing reached it.
    #[serde(rename = "sandbox_busy")]
    Busy,
    /// The sandbox is being made again on a new image: try once it runs.
    #[serde(rename = "sandbox_updating")]
    Updating,
    /// The project is not shared with this person.
    #[serde(rename = "share_none")]
    ShareNone,
    /// Only the sharer does this: stop, delete, and the sandbox's own.
    #[serde(rename = "sharer_only")]
    SharerOnly,
    #[serde(rename = "share_revoked")]
    ShareRevoked,
    /// The sharer's worker cannot be reached.
    #[serde(rename = "peer_unreachable")]
    PeerUnreachable,
    /// What shares do not do: teams or schedules across people, and the like.
    #[serde(rename = "peer_unsupported")]
    PeerUnsupported,
    /// Only sandbox projects and their chats can be shared.
    #[serde(rename = "not_sandbox")]
    NotSandbox,
    /// The folder is not a git repository; `make_git` makes it one.
    #[serde(rename = "not_git")]
    NotGit,
    /// Only the admin's devices manage people.
    #[serde(rename = "admin_only")]
    AdminOnly,
    /// The chat's agent is still starting: clients queue the message instead.
    #[serde(rename = "starting")]
    Starting,
    /// Only the owner changes this, never an agent.
    #[serde(rename = "owner_only")]
    OwnerOnly,
    /// What this target never takes: Claude or Git on the admin's project,
    /// Voice on any project.
    #[serde(rename = "sharing_not_here")]
    SharingNotHere,
    /// A person's Chats takes what the person has.
    #[serde(rename = "sharing_chats")]
    SharingChats,
    /// No such person, project, skill, server, vault, or item.
    #[serde(rename = "sharing_unknown")]
    SharingUnknown,
    /// Sharing is being changed elsewhere; nothing was changed.
    #[serde(rename = "sharing_busy")]
    SharingBusy,
    /// A made host is being changed, or its agents run (the sentence names
    /// them); one host is made at a time.
    #[serde(rename = "host_busy")]
    HostBusy,
    /// Making a host on a worker joined to no coordinator.
    #[serde(rename = "host_needs_coordinator")]
    HostNeedsCoordinator,
    /// Another worker's chat, on a worker's own app: read-only there.
    #[serde(rename = "worker_unreachable")]
    WorkerUnreachable,
    /// What only the coordinator does, while this worker's link is down.
    #[serde(rename = "coordinator_unreachable")]
    CoordinatorUnreachable,
}

impl Refusal {
    /// The reason and sentence of a worker error whose text starts with a
    /// refusal code and `: ` (docs/protocol.md, "Project sandboxes").
    pub fn parse(text: &str) -> Option<(Self, &str)> {
        let (code, sentence) = text.split_once(": ")?;
        let reason = match code {
            "sandbox_stopped" => Self::Stopped,
            "sandbox_unreachable" => Self::Unreachable,
            "sandbox_unavailable" => Self::Unavailable,
            "sandbox_unsupported" => Self::Unsupported,
            "sandbox_busy" => Self::Busy,
            "sandbox_updating" => Self::Updating,
            "share_none" => Self::ShareNone,
            "sharer_only" => Self::SharerOnly,
            "share_revoked" => Self::ShareRevoked,
            "peer_unreachable" => Self::PeerUnreachable,
            "peer_unsupported" => Self::PeerUnsupported,
            "not_sandbox" => Self::NotSandbox,
            "not_git" => Self::NotGit,
            "admin_only" => Self::AdminOnly,
            "starting" => Self::Starting,
            "owner_only" => Self::OwnerOnly,
            "sharing_not_here" => Self::SharingNotHere,
            "sharing_chats" => Self::SharingChats,
            "sharing_unknown" => Self::SharingUnknown,
            "sharing_busy" => Self::SharingBusy,
            "host_busy" => Self::HostBusy,
            "host_needs_coordinator" => Self::HostNeedsCoordinator,
            "worker_unreachable" => Self::WorkerUnreachable,
            "coordinator_unreachable" => Self::CoordinatorUnreachable,
            _ => return None,
        };
        let sentence = sentence.trim();
        Some((
            reason,
            if sentence.is_empty() {
                reason.sentence()
            } else {
                sentence
            },
        ))
    }

    /// What to tell people when the worker gave no sentence.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Stopped => "This agent's sandbox is stopped.",
            Self::Unreachable => "This agent's sandbox cannot be reached right now.",
            Self::Unavailable => "The container runtime on this host cannot be used.",
            Self::Unsupported => "Project sandboxes do not support this.",
            Self::Busy => "This sandbox is busy; nothing was sent. Try again shortly.",
            Self::Updating => {
                "This sandbox is being updated; nothing was sent. Try again once it runs."
            }
            Self::ShareNone => "This is not shared with you.",
            Self::SharerOnly => "Only the person who shares it can do this.",
            Self::ShareRevoked => "This is no longer shared with you.",
            Self::PeerUnreachable => "Their Vendetta cannot be reached right now.",
            Self::PeerUnsupported => "Shares do not support this.",
            Self::NotSandbox => "Only sandbox projects and their chats can be shared.",
            Self::NotGit => "This folder is not a git repository.",
            Self::AdminOnly => "Only the admin's devices can do this.",
            Self::Starting => {
                "This agent is still starting. Queue your message; it goes once the agent is up."
            }
            Self::OwnerOnly => "Only you can change this, not an agent.",
            Self::SharingNotHere => "This can't be shared there.",
            Self::SharingChats => "Their Chats gets what they have.",
            Self::SharingUnknown => "That isn't there any more.",
            Self::SharingBusy => "Sharing is being changed right now. Try again.",
            Self::HostBusy => "This host is busy. Try again once it is done.",
            Self::HostNeedsCoordinator => "Only a worker joined to a coordinator makes hosts.",
            Self::WorkerUnreachable => "This chat's worker can't be reached from here.",
            Self::CoordinatorUnreachable => {
                "The coordinator can't be reached right now. Try again once it's back."
            }
        }
    }
}

/// How long after the owner's Stop a chat whose agent has not exited offers
/// Force stop (`Topic::stopping_ms`); the worker's `FORCE_STOP_AFTER_MS`.
pub const FORCE_STOP_AFTER_MS: i64 = 10_000;

/// An agent chat.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Topic {
    pub id: String,
    /// The agent's name, without status symbols, icons, or the project.
    pub title: String,
    pub state: TopicState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub master: bool,
    /// The agent manages a team: the chats whose `managers` name it.
    pub manager: bool,
    /// On a manager's chat: its replies to team updates alert the owner as
    /// any reply does (its own Manager updates setting, else the global one);
    /// absent on any other chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_updates: Option<bool>,
    /// The chats of the managers whose teams this agent is in, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub managers: Vec<String>,
    /// The newest message read on any device.
    pub read: String,
    pub created_ms: Millis,
    /// The picture the owner chose, shown in place of the chat's initials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Avatar>,
    /// The tool calls the running agent has started and not yet finished,
    /// oldest first, or with none open the turn's newest, done: live state,
    /// never history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolCall>,
    /// The agent's subagents its harness lists as working, oldest started
    /// first, whatever the chat's state (background ones outlive a turn):
    /// live state, never history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<Subagent>,
    /// The pages pinned to this chat, in the order they were pinned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<Pin>,
    /// The agent is muted: its chat notifies no one, but for its alerts.
    pub muted: bool,
    /// The owner keeps the conversation: auto-delete never removes it.
    pub kept: bool,
    /// It goes once idle for the server's `ephemeral_after_ms`; its
    /// `deletes_ms`, live or stopped, is when, while it stays idle.
    pub ephemeral: bool,
    /// Its session reloads for new tools the admin shared once it is idle;
    /// live state, never history.
    pub reload_pending: bool,
    /// When its agent's status was last reported, while it reports no more
    /// (its harness's native bridge stopped): its state is stale since then; live
    /// state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_ms: Option<Millis>,
    /// While `limited`: when its provider's usage limit resets, where its
    /// harness knows; live state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_resets_ms: Option<Millis>,
    /// While `running` only for background work its ended turn left (sub-agents,
    /// shells, tasks; not servers): clients show it as background work since the
    /// turn ended, never as a running turn; live state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<TopicBackground>,
    /// While `running` a turn (not `background`): when the turn began, by the
    /// worker, so its elapsed time reads the same on every client and open;
    /// live state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_ms: Option<Millis>,
    /// Its harness's permission mode (`default`, `plan`, …) as it reports it,
    /// for the composer; absent where the harness reports none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// When the owner's Stop reached its agent, while it has not exited: clients
    /// show it stopping, and Force stop (`agents force_stop`) once
    /// `FORCE_STOP_AFTER_MS` passed; live state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopping_ms: Option<Millis>,
    /// Its agent runs an older build of its harness than a launch starts now:
    /// clients show "update available" with Restart (`agents restart`); live
    /// state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_build: Option<StaleBuild>,
    /// Its conversation's history could not be read from its transcript
    /// (`failed`), or is being read again at the owner's `retry_history`
    /// (`retrying`); absent once read. Clients show "Couldn't load this chat's
    /// history" with Retry while `failed`, never an empty chat; live state,
    /// never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<TopicHistory>,
    /// Its agent exited and its conversation can't continue (its saved
    /// conversation or project is gone): why, as a sentence. Clients show it
    /// with Delete in place of the composer; live state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    /// When auto-delete will remove this stopped conversation; absent while
    /// it is live, kept, otherwise exempt, or auto-delete is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletes_ms: Option<Millis>,
    /// The project sandbox the agent runs in; absent for the host's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<AgentSandbox>,
    /// Another worker of the coordinator runs the agent; absent for the
    /// server's own (docs/app-protocol.md, "Workers").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<TopicWorker>,
    /// The checkout or worktree its agent works in, by which a project's
    /// chats are grouped; absent in Chats and for another person's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<TopicCheckout>,
    /// The project file that declares the agent; absent for any other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<Declared>,
    /// Another person shares this chat; absent for one's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedFrom>,
    /// Who this chat is shared with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<ShareTo>,
    /// A new agent's start, until it is ready: clients show it in place of
    /// the agent's state, and queue what the owner writes meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Start>,
    /// The hash of the chat's conversation, as `vendetta://conversation/HASH`
    /// and command mode's `looking_at` name it; absent while none is bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    /// The chat's conversation as every endpoint of a coordinator's fleet
    /// names it alike, its worker's id with it: the coordinator's app and
    /// each worker's give the same chat their own `id`, so a client that
    /// switches endpoints finds its chats again by this. Absent while none is
    /// bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fleet_key: Option<String>,
    /// The harness provider ID (`claude`, `codex`, `omp`, `opencode`, …); absent while unbound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// While the owner has snoozed the chat: when it comes back, unless a
    /// question, an approval, an error or a new reply wakes it first. The
    /// owner's, the same on every device; absent once it wakes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed_until_ms: Option<Millis>,
    /// While the chat is settled (done with, never stopped or deleted): when
    /// and why. The owner's, the same on every device; absent once any new
    /// event brings it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<Settled>,
    /// What its agent's changes add up to and its pull request, where the
    /// worker knows them (the `diff` plugin's changes); live state, never history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<TopicGit>,
}

/// Where a pull request stands.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullState {
    Open,
    Merged,
    /// Closed without merging.
    Closed,
}

/// A chat's pull request.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TopicPull {
    pub number: u32,
    pub state: PullState,
}

/// What a row shows of its agent's work in git: the lines its open change
/// adds and removes (else its newest change's), and its pull request.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TopicGit {
    pub added: u32,
    pub removed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<TopicPull>,
}

/// Why a chat settled.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettledWhy {
    /// The owner settled it.
    Manual,
    /// Its pull request merged.
    PrMerged,
    /// Its pull request closed unmerged.
    PrClosed,
    /// The owner read the final reply of an agent that exited with nothing uncommitted.
    Read,
    /// It sat idle for `[app] settle_after`.
    Idle,
}

/// A settled chat: when it settled and why.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Settled {
    pub at_ms: Millis,
    pub why: SettledWhy,
}

/// Background work that keeps a chat's ended turn running.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TopicBackground {
    /// The jobs left running, servers not counted.
    pub jobs: u32,
    /// When the turn ended.
    pub since_ms: Millis,
}

/// A page pinned to a chat, as its file now is.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    /// The page's file name without `.html`; it stays the same as the agent
    /// rewrites the page.
    pub page: String,
    /// The page's `<title>`, or its file name made readable.
    pub title: String,
    /// The blob ID `fetch` returns the page's current content for.
    pub blob: String,
}

/// One tool call, as a terminal agent shows it: `⏺ Bash(cargo test)`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolCall {
    pub name: String,
    /// Its most telling input, shortened to one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Its result arrived: no call is open, and this was the turn's newest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

/// Brackets the key of a tool call after its tool line in a running turn's
/// text: `⏺ Bash(ls)` U+FDD1 `k3a9f0c1d` U+FDD1. The key names the call for a
/// [`LiveEdit`] and a [`ToolDetailRequest`]. A Unicode noncharacter, removed
/// from agent text, so it never collides; the kit strips it from what clients show.
pub const EDIT_MARK: char = '\u{FDD1}';

/// Whether a tool call's edit went through.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditStatus {
    /// The call was made; its result has not arrived (agy, which never says, shows `Applied`).
    Pending,
    Applied,
    /// The tool refused or failed: nothing changed.
    Failed,
}

/// One file's part of an edit, as a bounded unified diff.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditFile {
    pub path: String,
    /// Lines added and removed in all, also those `lines` leaves out.
    pub added: u32,
    pub removed: u32,
    /// The file did not exist: `lines` shows only its start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new_file: bool,
    /// `lines` stops short of the whole change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// At most 40 lines, each starting with its kind: `+` added, `-` removed,
    /// a space for context, `@` for where a hunk begins (then its heading, possibly empty).
    pub lines: Vec<String>,
}

/// The code change one tool call makes, live while the agent works.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiveEdit {
    /// Ties it to its tool line ([`EDIT_MARK`]): letters and digits.
    pub key: String,
    pub status: EditStatus,
    /// The files it changes, up to 6; empty in an update that only moves `status`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<EditFile>,
}

/// The most lines of a call's output [`ToolDetail`] keeps: its last ones.
pub const DETAIL_OUTPUT_LINES: usize = 40;
/// The most bytes of a call's output [`ToolDetail`] keeps, from its end.
pub const DETAIL_OUTPUT_BYTES: usize = 4096;
/// The most bytes of a call's input [`ToolDetail`] keeps, from its start.
pub const DETAIL_INPUT_BYTES: usize = 16 * 1024;

/// Where a tool call stands.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    /// Made, its result not yet written.
    Running,
    Ok,
    /// Its result says it failed.
    Failed,
}

/// What a client asks for when the owner expands a tool line: the call whose
/// [`EDIT_MARK`] key it carries, read from the agent's transcript at that
/// moment. Answered by `tool_detail_result`; the worker keeps nothing of it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolDetailRequest {
    pub request: String,
    /// The chat the line is in; absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// The line's key: letters and digits, at most 32.
    pub key: String,
}

/// One tool call in full, bounded.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolDetail {
    pub key: String,
    /// The tool's own name, as its line shows it.
    pub name: String,
    pub status: ToolStatus,
    /// What it was given, pretty-printed: a command as it was typed, arguments
    /// as indented JSON. At most [`DETAIL_INPUT_BYTES`], from its start.
    pub input: String,
    /// `input` stops short of the whole.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub input_truncated: bool,
    /// What it returned, as text: the last [`DETAIL_OUTPUT_LINES`] lines and
    /// [`DETAIL_OUTPUT_BYTES`] bytes. Absent while it runs, and when its
    /// harness does not record results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// `output` starts after the output's start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub output_truncated: bool,
}

/// The reply to `tool_detail`, to that connection alone and without `seq`.
/// `detail` is absent when the call can no longer be read: its transcript is
/// gone, its harness has none, or it is older than the worker reads.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolDetailResult {
    pub request: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<ToolDetail>,
}

/// What a [`Part`] is.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// Markdown text.
    Text,
    /// A tool call: its line and, when its harness keys its calls, its key.
    Tool,
    /// A code change drawn as a card.
    Edit,
    /// Consecutive tool calls folded into one line: `run`.
    Run,
}

/// One piece of a shown response, in the order the agent made them. The kit
/// builds them (`Message::parts`); a client draws them one after another.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub kind: PartKind,
    /// `Text`: the markdown. `Tool`: its line, `⏺ Bash(cargo test)`. Empty for `Edit`.
    pub text: String,
    /// `Tool` and `Edit`: the call's key; a `Tool` with none cannot be expanded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// `Edit`: the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<LiveEdit>,
    /// `Run`: the calls it folds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<ToolRun>,
}

/// Tool calls between two pieces of agent text, folded into one line.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolRun {
    /// The line: `Worked 9m · 17 tools · +14 −2`; `Working · 3 tools` while its calls go on.
    pub label: String,
    /// Calls in the run, edits included.
    pub tools: u32,
    /// How long it took, in seconds, when the chat's times tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    /// Lines the run's live edits added and removed; zero without any.
    pub added: u32,
    pub removed: u32,
    /// The run is the running turn's newest and its calls go on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub working: bool,
    /// The `Tool` parts it folds, in order; its edit cards follow it as parts of their own.
    pub parts: Vec<Part>,
}

/// A subagent working for a chat's agent, as its harness lists it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Subagent {
    /// Its harness's id, stable while it runs.
    pub id: String,
    /// Its task, as the call that started it described it.
    pub description: String,
    pub status: SubagentStatus,
    /// Its agent type, such as `Explore`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// When it started, for its running time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<Millis>,
    /// What its harness says it is doing, when that differs from its task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    /// Its calls in flight, oldest first, or with none open its newest, done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolCall>,
}

impl Subagent {
    /// Within the bounds a harness may send.
    pub fn valid(&self) -> bool {
        let short = |text: &Option<String>| {
            text.as_ref()
                .is_none_or(|text| !text.is_empty() && text.len() <= 256)
        };
        !self.id.is_empty()
            && self.id.len() <= 128
            && !self.description.is_empty()
            && self.description.len() <= 1024
            && short(&self.kind)
            && short(&self.name)
            && short(&self.model)
            && self
                .activity
                .as_ref()
                .is_none_or(|text| !text.is_empty() && text.len() <= 1024)
            && self.started_ms.is_none_or(|at| at > 0)
            && self.tools.len() <= 4
            && self.tools.iter().all(|tool| {
                !tool.name.is_empty()
                    && tool.name.len() <= 256
                    && tool
                        .detail
                        .as_ref()
                        .is_none_or(|detail| detail.len() <= 1024)
            })
    }
}

#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Pending,
    Running,
    /// Waiting on a permission dialog or its parent.
    Waiting,
}

/// A chat's picture: exactly one of an emoji or an image.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Avatar {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    /// A blob ID `fetch` returns: a square JPEG, PNG, or WebP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The image is one Vendetta drew for the conversation (a `gen-` ID,
    /// whose bytes never change), not one the owner set: the chat offers no
    /// Remove for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated: Option<bool>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct QueueItem {
    pub id: String,
    pub text: String,
}

/// An agent chat's messages waiting for the end of the agent's turn.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Queue {
    pub topic: String,
    pub items: Vec<QueueItem>,
    /// The item handed to the agent whose turn is still going.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sending: Option<String>,
    /// A refused message stopped the queue until the owner resumes it.
    pub paused: bool,
}

/// What the server offers this device.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Features {
    pub personal_hub: bool,
    /// Replies can be read aloud.
    pub narration: bool,
    /// Replies are rewritten for listening, so clients send them whole.
    pub narration_rewrite: bool,
    /// Voice can be transcribed, which spoken marks need.
    #[serde(default)]
    pub transcription: bool,
    /// The most voice one send carries, in seconds: one note, or all of a
    /// marked send's clips together. Clients stop recording there and send.
    pub voice_max_seconds: u32,
    /// The VAPID public key (base64url) a browser subscribes to Web Push
    /// with; absent while Web Push is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_push_key: Option<String>,
    /// This device's person is the admin.
    #[serde(default)]
    pub admin: bool,
    /// The server takes the `live` frame and shows Live Activities through
    /// APNs (`[plugins.app.apns]` set).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub live_activities: bool,
    /// A voice call can start: `[plugins.app.voice]` names a provider and a
    /// brain. Only the admin's devices get it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub voice_conversation: bool,
    /// The worker still runs a binary an install has since replaced: clients
    /// show a banner asking the owner to restart it. The admin's devices only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worker_outdated: bool,
    /// The hello asked for `deflate: "stream"` and gets it: every frame after
    /// this one is binary, continuing one raw deflate stream (RFC 1951), each
    /// ending at a sync flush with its last four bytes (`00 00 ff ff`) left off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deflate_stream: bool,
}

/// Where a voice call is.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VoiceCallPhase {
    /// Waiting for the voice provider's side to connect.
    Connecting,
    Live,
    /// A turn is open and unanswered.
    Thinking,
    Ended,
}

/// Why a voice call ended.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VoiceCallEnd {
    /// `voice_stop`.
    Stopped,
    /// The call reached its longest.
    Limit,
    /// The device's connection dropped, or the provider's side never connected.
    Connection,
    /// The voice provider ended it or went away.
    Provider,
    /// The brain ended it or went away.
    Brain,
    /// It could not start.
    Refused,
    /// A newer `voice_start` from the owner.
    Replaced,
    /// The brain hung up when asked to.
    Hangup,
}

/// `voice_start`: opens a voice call; one at a time per owner.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceCallStart {
    pub request: String,
    /// The agent's chat; absent for the Master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// The transport kinds the client implements, most preferred first.
    pub transports: Vec<String>,
}

/// The reply to `voice_start`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceCallStarted {
    pub request: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// `kind`, one of the client's `transports`, and that kind's fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<JsonObject>,
    /// When an unused transport stops working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_ms: Option<Millis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The `voice` event: a call's phase, focus, or focused agent changed.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceCall {
    pub session: String,
    pub phase: VoiceCallPhase,
    /// The focused agent's chat; absent for the Master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// That agent's state, as in `topics`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<TopicState>,
    /// Set when `phase` is `ended`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<VoiceCallEnd>,
}

/// `voice_focus`: talk about another agent, or the Master when `topic` is absent.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceCallFocus {
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
}

/// `voice_provider`, both ways: an event between the voice provider and the
/// client's transport module, as its transport kind defines it; at most 4 KiB.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceCallProvider {
    pub session: String,
    pub event: JsonObject,
}

/// `voice_stop`: ends the call.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct VoiceCallStop {
    pub session: String,
}

/// An agent harness as the apps show it. An id no
/// harness has shows as itself with the generic agent icon.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Harness {
    pub id: String,
    /// The one label every surface shows.
    pub name: String,
    /// Absent when it has none: the generic agent icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<HarnessLogo>,
    /// What it can do (docs/protocol.md, "Harnesses"); clients ignore ones
    /// they do not know.
    pub capabilities: Vec<String>,
    /// The efforts a launch takes, lowest first; empty for none.
    pub efforts: Vec<String>,
    /// New agents can run it.
    pub launchable: bool,
    /// Its harness is up.
    pub running: bool,
}

/// A harness's logo: blob IDs `fetch` returns, each named by its content, so
/// a client caches by ID. The SVG for browsers, a 96×96 PNG of it for the
/// rest; the dark variants for dark backgrounds, when the brand has them.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct HarnessLogo {
    pub svg: String,
    pub png: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg_dark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_dark: Option<String>,
}

/// The `harnesses` event: the whole list, replacing the last.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Harnesses {
    pub harnesses: Vec<Harness>,
}

/// The full state, sent when a device cannot resume from its cursor.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Snapshot {
    pub epoch: String,
    pub seq: Seq,
    pub device: String,
    pub features: Features,
    /// Every harness, in the server's order.
    #[serde(default)]
    pub harnesses: Vec<Harness>,
    pub groups: Vec<Group>,
    pub topics: Vec<Topic>,
    pub messages: Vec<Message>,
    pub root_read: String,
    pub queues: Vec<Queue>,
    /// The Progress of each chat that has one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub progress: Vec<AgentProgress>,
    /// The chats whose older messages the server holds past the snapshot's
    /// [`SNAPSHOT_MESSAGES`], by topic, `""` for the root chat: an `older`
    /// request reads them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub older: Vec<String>,
    /// Every worker of this server's coordinator, which a client connects to
    /// directly, with the same token, while the coordinator does not answer.
    /// Empty from a worker with no coordinator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workers: Vec<WorkerAddress>,
    /// The id of the worker this endpoint is, while it has a coordinator:
    /// a client paired with it never falls back from it, and reads another
    /// worker's chats read-only. Absent on the coordinator's app and on a
    /// worker with no coordinator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_worker: Option<String>,
    /// The chat list in the order every client shows it (`list` event).
    #[serde(default, skip_serializing_if = "ChatList::is_empty")]
    pub list: ChatList,
    /// The owner's pins (`pinned` event).
    #[serde(default, skip_serializing_if = "Pinned::is_empty")]
    pub pinned: Pinned,
}

/// The `list` event: every chat in the order every client shows it
/// (docs/app-protocol.md, Chat list), whole, replacing the last. The server
/// computes it; clients never sort it.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ChatList {
    /// The Master's chat, above every section; absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    /// The projects in order: Chats, pinned projects in pin order, then the rest.
    #[serde(default)]
    pub sections: Vec<ListSection>,
}

impl ChatList {
    pub fn is_empty(&self) -> bool {
        self.master.is_none() && self.sections.is_empty()
    }
}

/// One project's chats in the list.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ListSection {
    /// The group's ID; `ungrouped` for chats in none.
    pub id: String,
    /// The group's name; `Other` for chats in none.
    pub title: String,
    /// Its rows in display order, each manager followed by its team at any depth.
    pub rows: Vec<ListRow>,
}

/// One row of a section: a chat, and where it sits.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ListRow {
    /// The chat's topic ID. A chat with several managers has a row beneath each.
    pub topic: String,
    /// How many managers above it the row is listed beneath, 0 to 8; its
    /// manager is the nearest row above it one level up.
    pub depth: u32,
    /// The group it sorts in among its siblings; a reorder moves it only within it.
    pub band: ListBand,
    /// On a top-level row of a member none of whose managers share its
    /// project: its oldest manager's chat, which the row reads "Managed by".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_by: Option<String>,
    /// On a nested row whose chat's project differs from its manager's: the
    /// row shows the chat's project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
}

/// The groups a project's agents, and each team's members, are listed in,
/// top to bottom (docs/protocol.md, List order); a chat is in the first that matches.
#[typeshare]
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ListBand {
    /// In the owner's pins.
    Pinned,
    /// A project file declares it.
    Declared,
    /// Any other not exited.
    #[default]
    Live,
    Exited,
}

/// The `pinned` event: the owner's pins, both lists whole, replacing the last.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Pinned {
    /// Pinned agents' chats, as topic IDs, in the order pinned.
    #[serde(default)]
    pub agents: Vec<String>,
    /// Pinned projects by name, in pin order.
    #[serde(default)]
    pub projects: Vec<String>,
}

impl Pinned {
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.projects.is_empty()
    }
}

/// A worker of the coordinator, and where its app endpoint answers.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkerAddress {
    pub id: String,
    pub name: String,
    /// Its OS, as `std::env::consts::OS` names it (`linux`, `macos`).
    #[serde(default)]
    pub os: String,
    /// The owner's pick: a built-in icon's name or one emoji
    /// (`vendetta_protocol::worker_icon`); absent, the default for `os`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Its `wss://…/v1`, on the coordinator's app only; absent for a worker
    /// with no app endpoint, which apps never fall back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Whether the coordinator hears it now.
    pub state: WorkerState,
}

/// Whether the coordinator hears a worker, as its registry says.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Linked,
    /// Its chats take no input until it links again.
    Unreachable,
}

/// The newest messages of each chat a snapshot carries.
pub const SNAPSHOT_MESSAGES: usize = 20;

/// A `hello`'s `known` entry: a content key (`same`) of a message held in
/// `conversation`, the chat's `fleet_key`, else its id ("" for the root chat).
pub fn known_key(conversation: &str, key: &str) -> String {
    format!("{conversation}/{key}")
}

/// The project Vendetta makes and keeps itself: the Master's and every chat
/// started without a project. Every list shows it right below the Master.
pub const CHATS: &str = "Chats";
/// The most messages one `older` reply carries.
pub const MAX_OLDER: usize = 100;

/// A client's request for a chat's messages before one it holds, as when
/// the owner scrolls up past them or a snapshot left a gap.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Older {
    pub request: String,
    /// Absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// A message ID: messages ordered before it are read, whether or not the
    /// server still holds it. Empty: the chat's newest.
    pub before: String,
    /// At most [`MAX_OLDER`]; 50 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// The reply to `older`, to that connection alone and without `seq`: up to
/// `limit` messages before `before`, oldest first, and whether the server
/// holds older ones still.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OlderResult {
    pub request: String,
    /// Absent for the root chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub before: String,
    pub messages: Vec<Message>,
    pub more: bool,
}

/// A resumed connection; missed events follow.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Welcome {
    pub epoch: String,
    pub seq: Seq,
    pub device: String,
    pub features: Features,
    #[serde(default)]
    pub harnesses: Vec<Harness>,
    /// As the snapshot's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workers: Vec<WorkerAddress>,
    /// As the snapshot's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_worker: Option<String>,
    /// The chat list now, as the snapshot's; the missed events follow it.
    #[serde(default, skip_serializing_if = "ChatList::is_empty")]
    pub list: ChatList,
}

/// A conversation from Vendetta's activity history.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct HistoryEntry {
    /// A handle valid until the server lists history again.
    pub id: String,
    pub title: String,
    pub provider: String,
    pub project: String,
    pub state: TopicState,
    pub updated_ms: Millis,
    /// The app chat of this conversation, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Vendetta's identity for the conversation, which notification links hash.
    pub conversation_key: String,
    /// The agent is muted, by the owner or its manager: History lists it
    /// below the rest, and searches rank it after them.
    pub muted: bool,
    /// The owner keeps the conversation: auto-delete never removes it.
    pub kept: bool,
    /// It goes once idle for the server's `ephemeral_after_ms`; its
    /// `deletes_ms`, live or stopped, is when, while it stays idle.
    pub ephemeral: bool,
    /// When auto-delete will remove this stopped conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletes_ms: Option<Millis>,
    /// The project sandbox the agent runs in; absent for the host's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<AgentSandbox>,
    /// The project file that declares the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<Declared>,
    /// Another person shares this conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedFrom>,
    /// Its picture, as its chat's `avatar` would be: the owner's for its
    /// chat, else the one drawn for the conversation (`generated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<Avatar>,
}

/// `agents projects`' reply: every project, Chats among it, with the places
/// a new agent of each can start on.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectChoices {
    pub projects: Vec<ProjectChoice>,
}

/// A project a new agent can start in: a record, one repository wherever
/// its checkouts are. `create` takes its `id` as `project_id`, one of its
/// `places` as `place`, and `project_set` its `name`, `color`, and
/// `default_place`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectChoice {
    pub id: String,
    /// Unique among the projects.
    pub name: String,
    /// 0 to 11: hue `45 + 30 × color` degrees.
    pub color: u32,
    /// Where a launch with no `place` runs: `host` unless the owner set it.
    pub default_place: String,
    /// The built-in Chats project: agents outside any repository.
    pub chats: bool,
    /// Its live agents.
    pub agents: u32,
    /// Every place it could start on, `default_place` first.
    pub places: Vec<ProjectPlace>,
    /// Its checkouts and worktrees, by which a project's chats are grouped.
    pub checkouts: Vec<ProjectCheckout>,
}

/// A place a new agent could start on: `host`, this host, or a project
/// sandbox's name. It starts in its `checkout`, or with none, in a clone
/// when `clonable`; else it is refused, as `refused` and `reason` say.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectPlace {
    pub place: String,
    /// A host (`host`: this one or another worker; also when absent) or
    /// a project's sandbox; pickers list hosts first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PlaceKind>,
    /// A sandbox's host by its worker's name; none for this host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
    /// `linux` or `macos`; empty when the place did not say.
    pub os: String,
    pub tags: Vec<String>,
    /// The project's checkout there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// With no checkout, whether a start there clones one first.
    pub clonable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<ProjectRefusal>,
    /// Why it cannot start there, for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What a place is (docs/protocol.md, "Projects").
#[typeshare]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PlaceKind {
    /// This host, or another worker of the coordinator's.
    #[default]
    Host,
    /// A project sandbox: a container that runs only its own project.
    Sandbox,
}

/// Why a project's agent cannot start on a place (docs/protocol.md, "Projects").
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectRefusal {
    /// No project has that id.
    ProjectUnknown,
    /// No place has that name.
    PlaceUnknown,
    /// No checkout there and none can be cloned: the repository has no
    /// remote, or the person's sandbox gets no git.
    ProjectNoCheckout,
    /// Its remote does not answer from there.
    ProjectUnreachable,
    /// The place is another worker that does not answer now: not linked to
    /// the coordinator, or its answer failed.
    WorkerUnreachable,
}

/// One checkout or worktree of a project's repository on one place.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectCheckout {
    pub place: String,
    /// Its root, as the place sees it.
    pub path: String,
    /// Its folder's name, as lists show it.
    pub name: String,
    /// Its folder is gone; kept while history points at it.
    pub gone: bool,
}

/// The build of its harness a chat's agent runs, and the one a restart moves
/// it to, each where its file names a version.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct StaleBuild {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
}

/// The checkout a chat's agent works in: its project's chats are grouped
/// by it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TopicCheckout {
    /// `host` or a project sandbox's name.
    pub place: String,
    pub path: String,
    /// Its folder's name, as lists show it.
    pub name: String,
    /// The branch it has out, a detached one's short commit; absent when
    /// unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The agent's own folder in it, the home folder written `~`, as rows
    /// show it beside the branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// A model and effort; `None` leaves the provider's own default.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LaunchChoice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// What a new agent of one provider can run with: suggested models (any
/// other may be typed), and what the agents a manager creates run with
/// unless it names its own. Its efforts, and whether a running agent of it
/// takes another model and effort (`changes_model_live`), are its [`Harness`]'s.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LaunchProvider {
    pub provider: String,
    pub models: Vec<LaunchModel>,
    pub team: LaunchChoice,
    /// Every login a new agent of it can start on here: coordinator ones
    /// only while joined and served; a sandbox's, what its Sharing grants.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logins: Vec<LaunchLogin>,
    /// The login a start naming none takes, placement aside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_login: Option<AgentLogin>,
}

/// A model a provider's picker offers: `id`, what a launch or a change takes,
/// and `name`, how the provider shows it ("Opus 5.5"; Codex its id).
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LaunchModel {
    pub id: String,
    pub name: String,
    /// The login it runs on; the Login row's pick shows only its models.
    /// Absent: offered on every login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<LoginProvider>,
    /// Set when only that source of its login has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<LoginSource>,
}

/// `agents set_choice`: the model and effort a chat's running agent was
/// moved to, the part not changed absent. `queued` when it waits for the
/// running turn to end; `saved` when its restores run with them too.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AgentChoiceChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub queued: bool,
    pub saved: bool,
}

/// `agents team_choices` and `set_team_choice`: what the agents a manager
/// creates run with, by provider, unless its create names its own; a part
/// left out is that provider's `team` in `options`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TeamChoices {
    pub choices: std::collections::HashMap<String, LaunchChoice>,
}

/// `agents team_updates` and `set_team_updates`: whether a manager's replies to
/// team updates alert the owner as any reply does; the global setting for
/// `team_updates`, and the one `set_team_updates` set (a chat's effective one).
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TeamUpdates {
    pub on: bool,
}

/// What an owner's attachment is.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UploadKind {
    Photo,
    Voice,
    Document,
    /// A video, uploaded in pieces first and named by `upload`.
    Video,
}

/// A photo, voice note, document, or video a request carries, as `agents
/// create` takes them; `send`'s are these with `marks`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Upload {
    pub kind: UploadKind,
    pub mime: String,
    /// The file, base64; absent for an uploaded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// A video's or large document's complete upload (`upload_start`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// A voice note's length in seconds, as the device measured it; the
    /// server measures it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
}

/// Starts or resumes the upload of an owner's video or document.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UploadStart {
    /// The client's ID for it, unique on the device.
    pub upload: String,
    /// `video` or `document`.
    pub kind: UploadKind,
    pub mime: String,
    pub size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
}

/// One piece of an upload, at the bytes the server holds so far.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UploadChunk {
    pub upload: String,
    pub offset: u32,
    /// Base64, at most 4 MiB decoded.
    pub data: String,
}

/// Removes an upload.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UploadCancel {
    pub upload: String,
}

/// Where an upload stands, the reply to `upload_start` and `upload_chunk`.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct UploadStatus {
    pub upload: String,
    /// The bytes the server holds: the next chunk's offset.
    pub received: u32,
    pub size: u32,
    /// The piece size to send.
    pub chunk: u32,
    /// Every byte arrived and the video was checked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
    /// Why the server no longer holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `agents create`'s reply, sent at once: the new agent's chat, which shows
/// its start (`Topic::start`) until the agent is ready.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CreatedAgent {
    pub topic: String,
}

/// `agents retry`'s reply: the chat whose start runs again.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RetriedStart {
    pub topic: String,
}

/// Where a new agent's start is.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StartPhase {
    /// The worker is starting its process.
    Launching,
    /// Its process runs and does not take input yet.
    Waiting,
    /// A provider dialog in its terminal waits for the owner, such as
    /// trusting the folder; `reason` says which.
    NeedsYou,
    /// It did not start; `reason` says why, and `retry` whether Retry is offered.
    Failed,
}

/// A new agent's start, on its chat until the agent is ready.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Start {
    pub phase: StartPhase,
    /// The sentence to show: what waits on the owner, or why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When this phase began.
    pub since_ms: Millis,
    /// `agents retry {topic}` runs the start again; only while failed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
    /// A manager's start, which reports no `waiting` or `needs_you`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manager: bool,
}

/// `agents options`: the provider preselected for a new agent, and each
/// launchable provider's choices.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct LaunchOptions {
    pub default_provider: String,
    /// How long an ephemeral conversation stays idle before it goes.
    pub ephemeral_after_ms: Millis,
    pub providers: Vec<LaunchProvider>,
    /// Per project, the providers whose team model and effort there differ
    /// from their `team`, as that project's workflows set them.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub project_teams:
        std::collections::HashMap<String, std::collections::HashMap<String, LaunchChoice>>,
    /// Per place (`host`, a sandbox, `WORKER`, `WORKER/SANDBOX`), per
    /// harness, what placement rules deny there: only places and harnesses
    /// with something denied.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub placement:
        std::collections::HashMap<String, std::collections::HashMap<String, PlacementVerdict>>,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OverviewAgent {
    /// An ended conversation's history handle, which `resume` takes.
    pub id: String,
    pub title: String,
    pub provider: String,
    pub project: String,
    pub state: TopicState,
    /// What it is doing or asks, when the provider says.
    pub detail: String,
    pub updated_ms: Millis,
    /// Its app chat, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    pub conversation_key: String,
    /// The owner keeps the conversation: auto-delete never removes it.
    pub kept: bool,
    /// It goes once idle for the server's `ephemeral_after_ms`; its
    /// `deletes_ms`, live or stopped, is when, while it stays idle.
    pub ephemeral: bool,
    /// When auto-delete will remove this stopped conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletes_ms: Option<Millis>,
    /// The project sandbox the agent runs in; absent for the host's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<AgentSandbox>,
    /// The project file that declares the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared: Option<Declared>,
    /// Another person shares this conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedFrom>,
    /// A live agent's newest prompts, replies, and in-between text, oldest
    /// first, when it has a transcript.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peek: Vec<OverviewMessage>,
    /// A live agent's todo list of its current or last turn, in its chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo: Option<TodoProgress>,
    /// The schedule that started this live agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<String>,
    /// Muted chats are hidden in Overview unless "Show muted" is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muted: Option<bool>,
    /// When this agent last replied or finished a turn, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reply_ms: Option<Millis>,
}

/// One message of an overview peek, as one plain paragraph.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OverviewMessage {
    /// The owner's prompt, not the agent's text.
    pub owner: bool,
    /// The agent's text between steps, not a final reply.
    pub response: bool,
    pub text: String,
    pub ts_ms: Millis,
}

#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct OverviewTask {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_ms: Option<Millis>,
    pub all_day: bool,
    pub deadline: bool,
    pub overdue: bool,
}

/// Every project colour the server keeps, each live project's among them,
/// so lists colour projects with no live agent: what `project_colors` answers.
#[typeshare]
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectColors {
    pub colors: Vec<ProjectColor>,
}

/// A project's own colour, as `canvas_color` set it or the server gave it.
#[typeshare]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ProjectColor {
    pub project: String,
    /// Another person's shared project: their name, which `canvas_color` takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// 0 to 11: hue `45 + 30 × color` degrees.
    pub color: u32,
}

/// How far an agent is through its current turn's todo list.
#[typeshare]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TodoProgress {
    pub done: u32,
    pub total: u32,
}

/// A frame of the given `type` with the value's fields.
pub fn frame<T: Serialize>(kind: &str, value: &T) -> serde_json::Value {
    let mut frame = serde_json::to_value(value).expect("wire types serialize");
    frame["type"] = kind.into();
    frame
}

/// The status symbol the router leads a topic name with, split from the rest.
pub fn parse_name(name: &str) -> (TopicState, &str) {
    let Some((symbol, rest)) = name.split_once(' ') else {
        return (TopicState::Unknown, name);
    };
    let state = match symbol {
        "⚠" => TopicState::Approval,
        "?" => TopicState::Question,
        "▶" => TopicState::Running,
        "◑" => TopicState::Limited,
        "✓" => TopicState::Idle,
        "◌" => TopicState::Starting,
        "▷" => TopicState::TeamWorking,
        "○" => TopicState::Unknown,
        "■" => TopicState::Exited,
        _ => return (TopicState::Unknown, name),
    };
    (state, rest)
}

/// A name as people read it: without Nerd Font icons, the `project / `
/// prefix, or a harness's title markers such as ✳ and spinner frames.
pub fn clean_title(name: &str, project: Option<&str>) -> String {
    let visible: String = name
        .chars()
        .filter(|c| !matches!(*c as u32, 0xE000..=0xF8FF | 0xF0000..))
        .collect();
    let mut title = visible.trim();
    if let Some(rest) = project.and_then(|project| {
        title
            .strip_prefix(project)
            .and_then(|rest| rest.strip_prefix(" / "))
    }) {
        title = rest;
    }
    loop {
        let mut chars = title.chars();
        match (chars.next(), chars.next()) {
            (Some(first), Some(' '))
                if matches!(first as u32, 0x2800..=0x28FF) || "✳✱✶✻✽*·•".contains(first) =>
            {
                title = chars.as_str();
            }
            _ => break,
        }
    }
    let title = title.trim_start();
    if title.is_empty() {
        name.trim().to_owned()
    } else {
        title.to_owned()
    }
}

/// Yes on a deletion confirms it; Cancel and No back out.
pub fn button_role(text: &str, data: &str) -> Option<ButtonRole> {
    let lower = text.to_lowercase();
    if data.starts_with("x:") && data.ends_with(":yes") {
        Some(ButtonRole::Destructive)
    } else if data.starts_with("q:") && (data.contains(":custom-") || data.contains(":note-")) {
        Some(ButtonRole::Reply)
    } else if lower == "cancel"
        || lower == "no"
        || data.ends_with(":no")
        || ((data.starts_with("a:") || data.starts_with("k:")) && data.ends_with(":deny"))
    {
        Some(ButtonRole::Cancel)
    } else {
        None
    }
}

impl Message {
    pub fn new(
        id: String,
        topic: Option<String>,
        from: Sender,
        ts: Millis,
        kind: Kind,
        text: String,
    ) -> Self {
        Self {
            id,
            topic,
            from,
            ts,
            kind,
            text,
            format: TextFormat::Plain,
            bold: Vec::new(),
            responses: Vec::new(),
            thinking: Vec::new(),
            edits: Vec::new(),
            edits_link: None,
            progress: None,
            progress_update: None,
            progress_item: None,
            buttons: Vec::new(),
            question: None,
            answered: None,
            approval: None,
            secret: None,
            reply_prompt: false,
            reply_to: None,
            blobs: Vec::new(),
            client_id: None,
            outcome: None,
            reason: None,
            receipt: None,
            cancellable: false,
            edited: None,
            transcript: None,
            interrupted: false,
            history: false,
            quiet: false,
            routine: false,
            links: Vec::new(),
            same: Vec::new(),
            alert: None,
            page: None,
            timer: None,
            anchor: None,
            refs: Vec::new(),
            origin: None,
            rev: 0,
            marks: Vec::new(),
            marked: Vec::new(),
            spoken: Vec::new(),
            page_marks: Vec::new(),
            note: None,
        }
    }

    pub fn has_buttons(&self) -> bool {
        self.buttons.iter().any(|row| !row.is_empty())
    }

    pub fn offers(&self, data: &str) -> bool {
        self.buttons
            .iter()
            .flatten()
            .any(|button| button.data == data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use typeshare_core::{
        context::{ParseContext, ParseFileContext},
        language::{CrateName, Language, Swift, TypeScript},
    };

    fn generate(language: &mut dyn Language) -> String {
        let source = include_str!("lib.rs").to_owned();
        let parsed = typeshare_core::parser::parse(
            &ParseContext::default(),
            ParseFileContext {
                source_code: source,
                crate_name: CrateName::from("vendetta_app_wire"),
                file_name: "lib.rs".into(),
                file_path: "src/lib.rs".into(),
            },
        )
        .expect("wire types parse")
        .expect("wire types are marked");
        let mut out = Vec::new();
        language
            .generate_types(&mut out, &Default::default(), parsed)
            .expect("wire types generate");
        String::from_utf8(out).expect("generated text")
    }

    /// TypeScript string enums are runtime objects; the client compares plain
    /// strings, so each becomes a union of its values.
    fn string_unions(typescript: &str) -> String {
        let mut out = String::new();
        let mut lines = typescript.lines();
        while let Some(line) = lines.next() {
            let Some(name) = line
                .strip_prefix("export enum ")
                .and_then(|rest| rest.strip_suffix(" {"))
            else {
                out.push_str(line);
                out.push('\n');
                continue;
            };
            let mut values = Vec::new();
            for line in lines.by_ref() {
                if line == "}" {
                    break;
                }
                if let Some((_, value)) = line.split_once(" = ") {
                    values.push(value.trim_end_matches(',').to_owned());
                }
            }
            out.push_str(&format!("export type {name} = {};\n", values.join(" | ")));
        }
        out
    }

    fn mappings(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs
            .iter()
            .map(|(rust, other)| (rust.to_string(), other.to_string()))
            .collect()
    }

    /// Regenerates the clients' wire types; `UPDATE_WIRE=1` writes them.
    #[test]
    fn wire_types_are_current() {
        const HEADER: &str = "// Generated from crates/app-wire/src/lib.rs by its wire_types_are_current test; do not edit.\n";
        let mut swift = Swift {
            prefix: "Wire".into(),
            no_version_header: true,
            type_mappings: mappings(&[
                ("Millis", "Int64"),
                ("Seq", "UInt64"),
                ("Rev", "UInt64"),
                ("JsonObject", "[String: JSON]"),
            ]),
            default_decorators: vec!["Equatable".into(), "Sendable".into()],
            ..Default::default()
        };
        let mut typescript = TypeScript {
            no_version_header: true,
            type_mappings: mappings(&[
                ("Millis", "number"),
                ("Seq", "number"),
                ("Rev", "number"),
                ("JsonObject", "Record<string, unknown>"),
            ]),
            ..Default::default()
        };
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
        let outputs = [
            (
                root.join("web/src/kit/wire.ts"),
                format!("{HEADER}{}", string_unions(&generate(&mut typescript))),
            ),
            (
                root.join("ios/Packages/VendettaKit/Sources/VendettaKit/Wire.swift"),
                format!("{HEADER}{}", generate(&mut swift)),
            ),
        ];
        let update = vendetta_instance::var_os("UPDATE_WIRE").is_some();
        for (path, expected) in outputs {
            if update {
                std::fs::write(&path, &expected).unwrap();
            } else {
                let current = std::fs::read_to_string(&path).unwrap_or_default();
                assert!(
                    current == expected,
                    "{} is stale; run UPDATE_WIRE=1 cargo test -p vendetta-app-wire wire_types",
                    path.display()
                );
            }
        }
    }

    #[test]
    fn sharing_types_keep_their_wire_shape() {
        let origin: Origin = serde_json::from_value(serde_json::json!({
            "kind": "person", "name": "Ana", "via": {"kind": "agent", "name": "Shopper"}}))
        .unwrap();
        assert_eq!(origin.kind, OriginKind::Person);
        for (code, reason) in [
            ("sharer_only", Refusal::SharerOnly),
            ("sandbox_busy", Refusal::Busy),
            ("not_git", Refusal::NotGit),
        ] {
            assert_eq!(Refusal::parse(&format!("{code}: x")), Some((reason, "x")));
        }
    }

    #[test]
    fn secret_cards_keep_their_wire_shape() {
        let card = serde_json::json!({
            "request": "r1", "access": "save", "expires_ms": 600000,
            "requester": {"name": "Release", "provider": "claude", "project": "vendetta"},
            "save": {"provider": "Proton Pass", "title": "Cloudflare deploy",
                     "fields": ["password"], "vault": "v1",
                     "vaults": [{"id": "v1", "name": "Agents"}, {"id": "v2", "name": "Work"}]},
            "reason": "deploy the site",
            "choices": [{"scope": "session", "label": "This session", "data": "k:t:session"},
                        {"scope": "once", "label": "Once", "data": "k:t:once"}],
            "deny": "k:t:deny",
            "decision": {"state": "allowed", "scope": "session", "vault": "Work"}});
        let parsed: SecretCard = serde_json::from_value(card.clone()).unwrap();
        assert_eq!(parsed.access, SecretAccess::Save);
        assert_eq!(parsed.choices[1].scope, SecretScope::Once);
        assert_eq!(
            parsed.decision.as_ref().unwrap().state,
            SecretState::Allowed
        );
        assert_eq!(serde_json::to_value(&parsed).unwrap(), card);
        let _ = (
            SecretState::Denied,
            SecretState::Expired,
            SecretState::Closed,
        );
        let _ = (
            SecretScope::Project,
            SecretScope::Always,
            SecretAccess::Read,
        );
        let _: Option<SecretItem> = None;
    }

    #[test]
    fn titles_drop_markers_icons_and_the_project() {
        assert_eq!(
            clean_title("vendetta / ✳ Fix it", Some("vendetta")),
            "Fix it"
        );
        assert_eq!(clean_title("\u{f121} ⠋ Build", None), "Build");
        assert_eq!(clean_title("Master", None), "Master");
        assert_eq!(clean_title("✳", None), "✳");
        assert_eq!(clean_title("other / x", Some("vendetta")), "other / x");
    }

    #[test]
    fn roles_mark_deletion_and_backing_out() {
        assert_eq!(button_role("Yes", "x:1:yes"), Some(ButtonRole::Destructive));
        assert_eq!(button_role("No", "x:1:no"), Some(ButtonRole::Cancel));
        assert_eq!(
            button_role("Cancel", "q:1:cancel-0"),
            Some(ButtonRole::Cancel)
        );
        assert_eq!(button_role("1", "q:1:0:pick-0:0"), None);
        assert_eq!(button_role("Deny", "k:1:deny"), Some(ButtonRole::Cancel));
        assert_eq!(
            button_role("Other / custom", "q:0123:0:custom-0"),
            Some(ButtonRole::Reply)
        );
        assert_eq!(
            button_role("Add / edit note", "q:0123:1:note-2"),
            Some(ButtonRole::Reply)
        );
        assert_eq!(button_role("Done", "q:0123:0:done-0"), None);
        assert_eq!(button_role("Once", "k:1:once"), None);
    }
}
