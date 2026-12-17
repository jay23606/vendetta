//! Voice: the decisions of voice mode (`mode`), reading aloud (`read`), voice
//! calls (`call`), the level detector (`level`) and voice notes (`notes`).
//! The audio stays in each app: microphones, recognizers, players, sockets.
pub mod call;
pub mod level;
pub mod mode;
pub mod notes;
pub mod read;
