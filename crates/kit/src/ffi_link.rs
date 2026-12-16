//! The iOS kit's bindings for the link, requests, launching, places, and
//! secret cards: wire values come in as their JSON, results go out as records.
use crate::secret_card::{self, SecretCardWords};

/// A secret card's words, from its wire JSON; none when it cannot be read.
/// `harnesses` is the snapshot's list, in JSON.
#[uniffi::export]
pub fn secret_card_words(card: &str, harnesses: &str) -> Option<SecretCardWords> {
    let card = serde_json::from_str(card).ok()?;
    Some(secret_card::words(
        &card,
        &crate::harnesses::read(harnesses),
    ))
}

#[uniffi::export]
pub fn secret_time_left(expires_ms: i64, now_ms: i64) -> String {
    secret_card::time_left(expires_ms, now_ms)
}

/// One text rule for secret cards: text without its format characters, set
/// in its own direction.
#[uniffi::export]
pub fn secret_isolated(text: &str) -> String {
    secret_card::isolated(text)
}

/// The same text without its format characters, for a block of its own.
#[uniffi::export]
pub fn secret_plain(text: &str) -> String {
    secret_card::plain(text)
}
