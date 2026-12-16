//! The web client's bindings for the link, requests, launching, places, and
//! secret cards: wire values and results go as JSON text, times as numbers.
use crate::secret_card;
use wasm_bindgen::prelude::*;

/// A secret card's words as JSON, from its wire JSON; none when it cannot be
/// read. `harnesses` is the snapshot's list, in JSON.
#[wasm_bindgen(js_name = secretCardWords)]
pub fn secret_card_words(card: &str, harnesses: &str) -> Option<String> {
    let card = serde_json::from_str(card).ok()?;
    serde_json::to_string(&secret_card::words(
        &card,
        &crate::harnesses::read(harnesses),
    ))
    .ok()
}

#[wasm_bindgen(js_name = secretTimeLeft)]
pub fn secret_time_left(expires_ms: f64, now_ms: f64) -> String {
    secret_card::time_left(expires_ms as i64, now_ms as i64)
}

/// One text rule for secret cards: text without its format characters, set
/// in its own direction.
#[wasm_bindgen(js_name = secretIsolated)]
pub fn secret_isolated(text: &str) -> String {
    secret_card::isolated(text)
}

/// The same text without its format characters, for a block of its own.
#[wasm_bindgen(js_name = secretPlain)]
pub fn secret_plain(text: &str) -> String {
    secret_card::plain(text)
}
