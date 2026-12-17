//! wasm exports of push targets and stale notices (`push.rs`).
use crate::push;
use crate::wasm_chat::WebChatEngine;
use wasm_bindgen::prelude::*;

/// Whether a shown notice is one a clear removes.
#[wasm_bindgen(js_name = pushCleared)]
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

#[wasm_bindgen(js_class = ChatEngine)]
impl WebChatEngine {
    /// Where a push leads, as JSON `{kind: "open", topic?}` or `{kind: "wait"}`.
    #[wasm_bindgen(js_name = pushOpen)]
    pub fn push_open(&self, topic: Option<String>, fleet_key: Option<String>) -> String {
        let open = push::resolve_in(
            topic.as_deref(),
            fleet_key.as_deref(),
            &self.chat.state.topics,
        );
        serde_json::to_string(&open).unwrap_or_default()
    }
}
