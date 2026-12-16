//! What the open chat and its menus show, for the web client: the chat menu
//! ([`crate::chat_menu`]), its arguments and answer as JSON, and a message read
//! from its wire JSON.
use crate::chat_menu;
use crate::wasm_chat::WebChatEngine;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

/// A chat's menu as JSON sections of `{action, title, destructive, enabled,
/// badge}`, from its [`chat_menu::Chat`] and [`chat_menu::Context`] as JSON
/// and `names`, its managers' titles by chat.
/// `kind` is `row` (the default), `bar`, or `swipes` (leading, then trailing).
#[wasm_bindgen(js_name = chatMenu)]
pub fn chat_menu(kind: &str, chat: &str, context: &str, names: &str) -> String {
    let chat: chat_menu::Chat = serde_json::from_str(chat).unwrap_or_default();
    let context: chat_menu::Context = serde_json::from_str(context).unwrap_or_default();
    let names: HashMap<String, String> = serde_json::from_str(names).unwrap_or_default();
    let sections = match kind {
        "bar" => chat_menu::bar(&chat, &context),
        "swipes" => chat_menu::swipes(&chat, &context).into(),
        _ => chat_menu::menu(&chat, &context, &|id| names.get(id).cloned()),
    };
    serde_json::to_string(&sections).unwrap_or_default()
}

/// A message frame's payload as the engine reads it, as the web's `Message`
/// JSON; none when it is not one.
#[wasm_bindgen(js_name = messageFromWire)]
pub fn message_from_wire(json: &str) -> Option<String> {
    // A null field is read as an absent one, as the engine reads frames.
    let mut value = serde_json::from_str(json).ok()?;
    crate::chat::strip_nulls(&mut value);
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

/// A code block's colored runs as JSON `[{text, kind}]` (`crate::highlight`).
#[wasm_bindgen(js_name = codeTokens)]
pub fn code_tokens(code: &str, language: Option<String>) -> String {
    serde_json::to_string(&crate::highlight::highlight(code, language.as_deref()))
        .unwrap_or_default()
}

/// Which of a message's Markdown blocks show, as JSON `{start, end,
/// collapsible}` (`crate::excerpt`).
#[wasm_bindgen(js_name = markdownShown)]
pub fn markdown_shown(
    text: &str,
    limit: Option<u32>,
    tail: bool,
    collapsed: bool,
    toggle: bool,
) -> String {
    let shown =
        crate::excerpt::of_markdown(text, limit.map(|l| l as usize), tail, collapsed, toggle);
    serde_json::to_string(&shown).unwrap_or_default()
}

/// The reference a link names, as JSON `{hash, anchor?}` (`crate::references`).
#[wasm_bindgen(js_name = referenceParse)]
pub fn reference_parse(link: &str) -> Option<String> {
    crate::references::parse(link).and_then(|r| serde_json::to_string(&r).ok())
}

/// A reference from a hash and maybe an anchor, as JSON; none without a valid hash.
#[wasm_bindgen(js_name = referenceOfParts)]
pub fn reference_of_parts(hash: &str, anchor: Option<String>) -> Option<String> {
    crate::references::of_parts(hash, anchor.as_deref())
        .and_then(|r| serde_json::to_string(&r).ok())
}

/// The hash naming a conversation by its key.
#[wasm_bindgen(js_name = conversationHash)]
pub fn conversation_hash(key: &str) -> String {
    crate::references::conversation_hash(key)
}

#[wasm_bindgen(js_class = ChatEngine)]
impl WebChatEngine {
    /// The chat held here a conversation hash names, `linked` the tapped
    /// message's refs as JSON (`references::topic_of`).
    #[wasm_bindgen(js_name = referenceTopic)]
    pub fn reference_topic(&self, hash: &str, linked: Option<String>) -> Option<String> {
        let linked: Vec<vendetta_app_wire::Ref> = linked
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        crate::references::topic_of(&self.chat.state, hash, &linked)
    }

    /// The message a reply's anchor names in a chat (`references::reply`).
    #[wasm_bindgen(js_name = referenceReply)]
    pub fn reference_reply(&self, topic: Option<String>, anchor: &str) -> Option<String> {
        crate::references::reply(&self.chat.state, topic.as_deref(), anchor)
    }
}
