//! UniFFI exports of push targets and stale notices (`push.rs`).
use crate::ffi_chat::ChatEngine;
use crate::push::{self, PushOpen};

/// Whether a shown notice is one a clear removes.
#[uniffi::export]
pub fn push_cleared(
    topic: Option<String>,
    message: Option<String>,
    clear_topic: Option<String>,
    upto: Option<String>,
    clear_message: Option<String>,
) -> bool {
    push::cleared(
        topic.as_deref(),
        message.as_deref(),
        clear_topic.as_deref(),
        upto.as_deref(),
        clear_message.as_deref(),
    )
}

#[uniffi::export]
impl ChatEngine {
    /// Where a push for `topic` and `fleet_key` leads among the chats listed.
    pub fn push_open(&self, topic: Option<String>, fleet_key: Option<String>) -> PushOpen {
        self.with(|chat| {
            push::resolve_in(topic.as_deref(), fleet_key.as_deref(), &chat.state.topics)
        })
    }
}
