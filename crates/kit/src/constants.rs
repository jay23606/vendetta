//! Words and limits both apps show as they are, from one place.

/// The voice a recording, or a marked send's recordings together, may take
/// before the server says its own limit, in seconds.
pub const VOICE_SECONDS: i64 = 300;
/// How long a request's answers take no press once they came to stand where they are, in
/// milliseconds: a finger on its way to what stood there before never lands on them.
pub const ANSWER_GUARD_MS: i64 = 600;
/// How often command mode notes what waits and what is in sight, in milliseconds: words are for
/// what waited as they began, and speech is noticed only after that.
pub const COMMAND_NOTE_MS: i64 = 250;
pub use crate::files::{CHANGED_MESSAGE, TRUST_NOTE};
pub use crate::pages::NO_REPLY;
/// The built-in project's name, which lists show right below the Master.
pub use vendetta_app_wire::CHATS;
