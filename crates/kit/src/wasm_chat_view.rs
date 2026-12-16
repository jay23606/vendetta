//! What the open chat and its menus show, for the web client: the chat menu
//! ([`crate::chat_menu`]), its arguments and answer as JSON, and a message read
//! from its wire JSON.
use crate::chat_menu;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

/// A chat's menu as JSON sections of `{action, title, destructive, enabled,
/// badge}`, from its [`chat_menu::Chat`] and [`chat_menu::Context`] as JSON
/// and `names`, its managers' titles by chat.
#[wasm_bindgen(js_name = chatMenu)]
pub fn chat_menu(chat: &str, context: &str, names: &str) -> String {
    let chat: chat_menu::Chat = serde_json::from_str(chat).unwrap_or_default();
    let context: chat_menu::Context = serde_json::from_str(context).unwrap_or_default();
    let names: HashMap<String, String> = serde_json::from_str(names).unwrap_or_default();
    serde_json::to_string(&chat_menu::menu(&chat, &context, &|id| {
        names.get(id).cloned()
    }))
    .unwrap_or_default()
}

/// A message frame's payload as the engine reads it, as the web's `Message`
/// JSON; none when it is not one.
#[wasm_bindgen(js_name = messageFromWire)]
pub fn message_from_wire(json: &str) -> Option<String> {
    let value = serde_json::from_str(json).ok()?;
    crate::models::Message::from_json(value).map(|m| crate::wasm_chat::message_json(&m))
}

/// What an agent state reads as: "Ready", "Question waiting".
#[wasm_bindgen(js_name = agentStateLabel)]
pub fn agent_state_label(state: &str) -> String {
    crate::models::AgentState::parse(state).label().to_owned()
}

/// A composer's Markdown as styled lines, as JSON `[{block, runs: [{text, style, link?}], fence?}]`.
#[wasm_bindgen(js_name = richParse)]
pub fn rich_parse(markdown: &str) -> String {
    serde_json::to_string(&crate::rich_text::parse(markdown)).unwrap_or_default()
}

/// Styled lines, as `richParse` gives them, as the Markdown a composer sends.
#[wasm_bindgen(js_name = richWrite)]
pub fn rich_write(paragraphs: &str) -> String {
    let paragraphs: Vec<crate::rich_text::Paragraph> =
        serde_json::from_str(paragraphs).unwrap_or_default();
    crate::rich_text::write(&paragraphs)
}

/// One line's inline Markdown as JSON runs.
#[wasm_bindgen(js_name = richInline)]
pub fn rich_inline(text: &str) -> String {
    serde_json::to_string(&crate::rich_text::inline(text)).unwrap_or_default()
}

/// JSON runs as one line's inline Markdown.
#[wasm_bindgen(js_name = richInlineMarkdown)]
pub fn rich_inline_markdown(runs: &str) -> String {
    let runs: Vec<crate::rich_text::Run> = serde_json::from_str(runs).unwrap_or_default();
    crate::rich_text::inline_markdown(&runs)
}
