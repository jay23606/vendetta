//! Telegram markdown chunking and progress message rendering.

use super::super::{Format, Rendered, StyledText};
use serde_json::json;
use vendetta_telegram_bot::render::{self, Chunk};

pub(super) use vendetta_telegram_bot::render::MAX_UNITS;

fn into_rendered(chunk: Chunk) -> Rendered {
    Rendered {
        payload: json!({
            "text": chunk.text,
            "entities": chunk.entities,
            "link_preview_options": {"is_disabled": true},
        }),
    }
}

fn into_rendered_vec(chunks: Vec<Chunk>) -> Vec<Rendered> {
    chunks.into_iter().map(into_rendered).collect()
}

pub(super) fn render(text: &str, format: Format) -> Vec<Rendered> {
    let chunks = match format {
        Format::Plain => render::render_plain(text, MAX_UNITS),
        Format::Question => {
            render::render_plain_prefixed(text, super::super::QUESTION_PREFIX, MAX_UNITS)
        }
        Format::Markdown => render::render_markdown_default(text),
    };
    into_rendered_vec(chunks)
}

pub(super) fn render_styled(text: &StyledText) -> Vec<Rendered> {
    into_rendered_vec(render::render_styled(
        &text.text, text.units, &text.bold, &text.code, MAX_UNITS,
    ))
}

pub(super) fn render_progress_footer(text: &str, footer: &StyledText) -> Vec<Rendered> {
    into_rendered_vec(render::render_progress_footer(
        text,
        &footer.text,
        footer.units,
        &footer.bold,
        MAX_UNITS,
    ))
}

pub(super) fn render_progress(text: &str) -> Rendered {
    into_rendered(render::render_progress(text, MAX_UNITS))
}

#[cfg(test)]
#[path = "rendering/tests.rs"]
mod tests;
