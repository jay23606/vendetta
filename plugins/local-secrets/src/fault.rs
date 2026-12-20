//! What a failed call answers: a code and fixed words. No name a caller chose
//! (a vault, an item, a field) and no value is ever part of the words.

use std::fmt;
use vendetta_protocol::secrets::ErrorCode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub code: ErrorCode,
    pub words: &'static str,
}

impl Fault {
    pub const fn new(code: ErrorCode, words: &'static str) -> Self {
        Self { code, words }
    }

    pub const fn failed(words: &'static str) -> Self {
        Self::new(ErrorCode::Failed, words)
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.words.is_empty() {
            out.write_str(self.code.as_str())
        } else {
            write!(out, "{}: {}", self.code.as_str(), self.words)
        }
    }
}

pub const NOT_FOUND: Fault = Fault::new(ErrorCode::NotFound, "");
pub const NO_FIELD: Fault = Fault::new(ErrorCode::NoField, "");
pub const EXISTS: Fault = Fault::new(ErrorCode::Exists, "the vault holds that title");
pub const TOO_LARGE: Fault = Fault::new(ErrorCode::TooLarge, "");
pub const UNKNOWN_BEHALF: Fault = Fault::new(
    ErrorCode::Denied,
    "a call on behalf of anyone but a plugin is refused",
);
pub const WORKER_ONLY: Fault = Fault::new(
    ErrorCode::Denied,
    "only the worker or coordinator calls this provider",
);
pub const NOT_OWNER: Fault = Fault::new(
    ErrorCode::Denied,
    "the item belongs to another plugin or to the owner",
);
pub const UPDATE_ONLY_FOR_PLUGINS: Fault = Fault::new(
    ErrorCode::Denied,
    "update is for the plugin that saved the item",
);
pub const LOCKED: Fault = Fault::new(
    ErrorCode::Locked,
    "the vault key could not be opened (systemd-creds)",
);
pub const CORRUPT: Fault = Fault::new(
    ErrorCode::Failed,
    "a vault file is damaged or sealed with another key",
);
pub const BAD_NAME: Fault = Fault::new(
    ErrorCode::Failed,
    "a vault is 1 to 64 characters of letters, digits, space, '.', '_' or '-', not starting with '.'",
);
pub const STORE: Fault = Fault::failed("the vault folder could not be written");
pub const STOPPED: Fault = Fault::failed("the call was cancelled");
pub const TIMED_OUT: Fault = Fault::failed("the provider did not answer in time");
