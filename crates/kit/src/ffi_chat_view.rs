//! What the open chat and its menus show, for the iOS kit through UniFFI:
//! the chat menu ([`crate::chat_menu`]), a message read from its wire JSON,
//! and agent states' labels.
use crate::{chat_menu, rich_text};
use std::collections::HashMap;

/// [`chat_menu::Chat`].
#[derive(uniffi::Record)]
pub struct KitMenuChat {
    pub master: bool,
    pub manager: bool,
    pub managers: Vec<String>,
    pub muted: bool,
    pub kept: bool,
    pub ephemeral: bool,
    pub declared: bool,
    pub startable: bool,
    pub starting: bool,
    pub retry: bool,
    pub running: bool,
    pub exited: bool,
    pub shared: Option<bool>,
    pub stopping: bool,
    pub update: bool,
}

/// [`chat_menu::Context`].
#[derive(uniffi::Record)]
pub struct KitMenuContext {
    pub window: bool,
    pub interrupt: bool,
    pub voice: bool,
    pub voice_mode: bool,
    pub unread: bool,
    pub unreachable: bool,
    pub pinned: bool,
    pub under: Option<String>,
    pub pending: Vec<String>,
}

/// [`chat_menu::Item`].
#[derive(uniffi::Record)]
pub struct KitMenuItem {
    pub action: String,
    pub title: String,
    pub destructive: bool,
    pub enabled: bool,
    pub badge: Option<String>,
}

/// A chat's menu in sections; `names` holds its managers' titles by chat.
#[uniffi::export]
pub fn chat_menu(
    chat: KitMenuChat,
    context: KitMenuContext,
    names: HashMap<String, String>,
) -> Vec<Vec<KitMenuItem>> {
    let chat = chat_menu::Chat {
        master: chat.master,
        manager: chat.manager,
        managers: chat.managers,
        muted: chat.muted,
        kept: chat.kept,
        ephemeral: chat.ephemeral,
        declared: chat.declared,
        startable: chat.startable,
        starting: chat.starting,
        retry: chat.retry,
        running: chat.running,
        exited: chat.exited,
        shared: chat.shared,
        stopping: chat.stopping,
        update: chat.update,
    };
    let context = chat_menu::Context {
        window: context.window,
        interrupt: context.interrupt,
        voice: context.voice,
        voice_mode: context.voice_mode,
        unread: context.unread,
        unreachable: context.unreachable,
        pinned: context.pinned,
        under: context.under,
        pending: context.pending,
    };
    chat_menu::menu(&chat, &context, &|id| names.get(id).cloned())
        .into_iter()
        .map(|section| {
            section
                .into_iter()
                .map(|item| KitMenuItem {
                    action: item.action.to_owned(),
                    title: item.title,
                    destructive: item.destructive,
                    enabled: item.enabled,
                    badge: item.badge,
                })
                .collect()
        })
        .collect()
}

/// A message frame's payload, as the engine reads it, packed as the engine's
/// reports pack messages; none when it is not one.
#[uniffi::export]
pub fn message_from_json(json: String) -> Option<Vec<u8>> {
    let value = serde_json::from_str(&json).ok()?;
    crate::models::Message::from_json(value).map(|m| crate::ffi_chat::pack([&m]))
}

/// What an agent state reads as: "Ready", "Question waiting".
#[uniffi::export]
pub fn agent_state_label(state: String) -> String {
    crate::models::AgentState::parse(&state).label().to_owned()
}

/// [`rich_text::Run`]: `style` holds bold 1, italic 2, strike 4, code 8.
#[derive(uniffi::Record)]
pub struct KitRichRun {
    pub text: String,
    pub style: u8,
    pub link: Option<String>,
}

/// [`rich_text::Paragraph`]: `block` is `plain`, `quote`, `bullet`, or `code`.
#[derive(uniffi::Record)]
pub struct KitRichParagraph {
    pub block: String,
    pub runs: Vec<KitRichRun>,
    pub fence: Option<String>,
}

fn run_out(run: rich_text::Run) -> KitRichRun {
    KitRichRun {
        text: run.text,
        style: run.style,
        link: run.link,
    }
}

fn run_in(run: KitRichRun) -> rich_text::Run {
    rich_text::Run {
        text: run.text,
        style: run.style,
        link: run.link,
    }
}

fn block_name(block: rich_text::Block) -> &'static str {
    match block {
        rich_text::Block::Plain => "plain",
        rich_text::Block::Quote => "quote",
        rich_text::Block::Bullet => "bullet",
        rich_text::Block::Code => "code",
    }
}

fn block_of(name: &str) -> rich_text::Block {
    match name {
        "quote" => rich_text::Block::Quote,
        "bullet" => rich_text::Block::Bullet,
        "code" => rich_text::Block::Code,
        _ => rich_text::Block::Plain,
    }
}

/// A composer's Markdown as styled lines.
#[uniffi::export]
pub fn rich_parse(markdown: String) -> Vec<KitRichParagraph> {
    rich_text::parse(&markdown)
        .into_iter()
        .map(|p| KitRichParagraph {
            block: block_name(p.block).to_owned(),
            runs: p.runs.into_iter().map(run_out).collect(),
            fence: p.fence,
        })
        .collect()
}

/// Styled lines as the Markdown a composer sends.
#[uniffi::export]
pub fn rich_write(paragraphs: Vec<KitRichParagraph>) -> String {
    let paragraphs: Vec<rich_text::Paragraph> = paragraphs
        .into_iter()
        .map(|p| rich_text::Paragraph {
            block: block_of(&p.block),
            runs: p.runs.into_iter().map(run_in).collect(),
            fence: p.fence,
        })
        .collect();
    rich_text::write(&paragraphs)
}

/// One line's inline Markdown as runs.
#[uniffi::export]
pub fn rich_inline(text: String) -> Vec<KitRichRun> {
    rich_text::inline(&text).into_iter().map(run_out).collect()
}

/// One line's runs as inline Markdown.
#[uniffi::export]
pub fn rich_inline_markdown(runs: Vec<KitRichRun>) -> String {
    rich_text::inline_markdown(&runs.into_iter().map(run_in).collect::<Vec<_>>())
}

/// Neighbouring runs in the same style and link as one; empty ones gone.
#[uniffi::export]
pub fn rich_merge(runs: Vec<KitRichRun>) -> Vec<KitRichRun> {
    rich_text::merge(runs.into_iter().map(run_in).collect())
        .into_iter()
        .map(run_out)
        .collect()
}
