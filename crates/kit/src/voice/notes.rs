//! The owner's voice notes: how long one may run, what the recorder says as
//! it nears that, and which of the notes a device keeps until Vendetta
//! accepts them go. Cases: `fixtures/kit/voice_notes.json`.
use crate::constants::VOICE_SECONDS;
use serde::{Deserialize, Serialize};

/// The time left shows once this many seconds remain.
pub const TIME_LEFT_FROM: f64 = 60.0;
/// Kept notes: the newest this many, none older than `KEPT_AGE_MS`.
pub const KEPT_COUNT: usize = 20;
pub const KEPT_AGE_MS: i64 = 7 * 24 * 3600 * 1000;

/// The limit a recording takes in seconds: the server's last word when it is
/// a whole number of at least one (a fraction is cut), else the standard.
pub fn limit(server: Option<f64>) -> u32 {
    match server {
        Some(seconds) if seconds.is_finite() && seconds >= 1.0 => {
            seconds.floor().min(u32::MAX as f64) as u32
        }
        _ => VOICE_SECONDS as u32,
    }
}

/// Whole seconds left, rounded up, once a minute or less remains; none before.
pub fn time_left(elapsed: f64, limit: f64) -> Option<u32> {
    let left = (limit - elapsed).max(0.0);
    (left <= TIME_LEFT_FROM).then(|| left.ceil() as u32)
}

/// `0:42 left`, as the recorder shows it.
pub fn left_label(seconds: u32) -> String {
    format!("{}:{:02} left", seconds / 60, seconds % 60)
}

/// A kept note: its ID, and when it was recorded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KeptVoiceNote {
    pub id: String,
    pub at_ms: i64,
}

/// Which kept notes go: all but the newest `KEPT_COUNT`, and any older than
/// `KEPT_AGE_MS`. `notes` come in the order kept: of two recorded in the same
/// millisecond, the one kept later is newer.
pub fn expired(notes: &[KeptVoiceNote], now_ms: i64) -> Vec<String> {
    let mut ordered: Vec<(usize, &KeptVoiceNote)> = notes.iter().enumerate().collect();
    ordered.sort_by(|(i, a), (j, b)| b.at_ms.cmp(&a.at_ms).then(j.cmp(i)));
    ordered
        .into_iter()
        .enumerate()
        .filter(|(rank, (_, note))| *rank >= KEPT_COUNT || now_ms - note.at_ms > KEPT_AGE_MS)
        .map(|(_, (_, note))| note.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn notes_keep_what_both_apps_kept() {
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../fixtures/kit/voice_notes.json");
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for case in fixture["limit"].as_array().unwrap() {
            assert_eq!(
                limit(case["server"].as_f64()),
                case["limit"].as_u64().unwrap() as u32,
                "{case}"
            );
        }
        for case in fixture["left"].as_array().unwrap() {
            let got = time_left(
                case["elapsed"].as_f64().unwrap(),
                case["limit"].as_f64().unwrap(),
            );
            assert_eq!(got, case["left"].as_u64().map(|v| v as u32), "{case}");
        }
        for case in fixture["label"].as_array().unwrap() {
            assert_eq!(
                left_label(case[0].as_u64().unwrap() as u32),
                case[1].as_str().unwrap()
            );
        }
        for case in fixture["expired"].as_array().unwrap() {
            let notes: Vec<KeptVoiceNote> = serde_json::from_value(case["notes"].clone()).unwrap();
            let want: Vec<String> = serde_json::from_value(case["expired"].clone()).unwrap();
            assert_eq!(
                expired(&notes, case["now"].as_i64().unwrap()),
                want,
                "{}",
                case["name"]
            );
        }
    }
}
