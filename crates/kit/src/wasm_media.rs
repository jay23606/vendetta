//! Streamed media for the web client: `media_result` grants, the grants a
//! device holds (`MediaGrants`), and kept copies, as JSON where records.
use crate::media::{self, StreamGrant};
use serde::Serialize;
use wasm_bindgen::prelude::*;

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// A `media_result`'s grant as JSON `{kind: "url", url, expires} | {kind: "gone" | "refused", message}`.
#[wasm_bindgen(js_name = mediaParseResult)]
pub fn media_parse_result(frame: &str, endpoint: Option<String>, now_ms: f64) -> Option<String> {
    let value = serde_json::from_str(frame).ok()?;
    media::parse_result(&value, endpoint.as_deref(), now_ms as i64).map(|(_, grant)| json(&grant))
}

#[wasm_bindgen(js_name = mediaResolve)]
pub fn media_resolve(path: &str, endpoint: Option<String>) -> Option<String> {
    media::resolve(path, endpoint.as_deref())
}

#[wasm_bindgen(js_name = mediaStreamFailure)]
pub fn media_stream_failure(status: Option<u16>, decode_error: bool) -> String {
    json(&media::stream_failure(status, decode_error))
        .trim_matches('"')
        .to_owned()
}

#[wasm_bindgen(js_name = mediaRefreshDelay)]
pub fn media_refresh_delay(expires: f64, now_ms: f64) -> f64 {
    media::refresh_delay(expires as i64, now_ms as i64) as f64
}

/// Copies as parallel lists: ids, bytes, and when each was last used.
#[wasm_bindgen(js_name = mediaEvictions)]
pub fn media_evictions(
    ids: Vec<String>,
    bytes: &[f64],
    used: &[f64],
    cap: f64,
    keep: Vec<String>,
) -> Vec<String> {
    let copies: Vec<(String, i64, i64)> = ids
        .into_iter()
        .zip(bytes.iter().zip(used))
        .map(|(id, (b, u))| (id, *b as i64, *u as i64))
        .collect();
    media::evictions(&copies, cap as i64, &keep)
}

#[wasm_bindgen(js_name = mediaFramesPerSecond)]
pub fn media_frames_per_second(rate: Option<f64>) -> f64 {
    media::frames_per_second(rate)
}

/// The grants this device holds. `need` answers JSON `{have: grant}` or `{ask: scope}`.
#[wasm_bindgen(js_name = MediaGrants)]
#[derive(Default)]
pub struct WebMediaGrants {
    grants: media::Grants,
}

fn read_grant(text: &str) -> Option<StreamGrant> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let message = || {
        value
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    Some(match value.get("kind")?.as_str()? {
        "url" => StreamGrant::Url {
            url: value.get("url")?.as_str()?.to_owned(),
            expires: value.get("expires")?.as_f64()? as i64,
        },
        "gone" => StreamGrant::Gone { message: message() },
        _ => StreamGrant::Refused { message: message() },
    })
}

#[wasm_bindgen(js_class = MediaGrants)]
impl WebMediaGrants {
    #[wasm_bindgen(constructor)]
    pub fn new() -> WebMediaGrants {
        WebMediaGrants::default()
    }

    pub fn held(&mut self, endpoint: &str, epoch: &str, blob: &str, now_ms: f64) -> Option<String> {
        self.grants
            .held(endpoint, epoch, blob, now_ms as i64)
            .map(|grant| json(&grant))
    }

    pub fn need(
        &mut self,
        endpoint: &str,
        epoch: &str,
        blob: &str,
        renew: bool,
        now_ms: f64,
    ) -> String {
        match self
            .grants
            .need(endpoint, epoch, blob, renew, now_ms as i64)
        {
            media::Need::Have(grant) => json(&serde_json::json!({ "have": grant })),
            media::Need::Ask { scope } => json(&serde_json::json!({ "ask": scope })),
        }
    }

    /// `grant` as `need` or `mediaParseResult` gave it.
    pub fn settle(&mut self, scope: &str, blob: &str, grant: &str) {
        if let Some(grant) = read_grant(grant) {
            self.grants.settle(scope, blob, &grant);
        }
    }

    #[wasm_bindgen(js_name = dropUrl)]
    pub fn drop_url(&mut self, blob: &str) {
        self.grants.drop_url(blob);
    }

    pub fn clear(&mut self) {
        self.grants.clear();
    }
}

fn cues(json: &str) -> Vec<crate::subtitles::KitCue> {
    serde_json::from_str(json).unwrap_or_default()
}

/// What a track shows over the whole video, from its cues' JSON, as JSON
/// `[{startMs, endMs, text}]`: computed once when it loads.
#[wasm_bindgen(js_name = subtitleCaptionSpans)]
pub fn subtitle_caption_spans(cues_json: &str) -> String {
    json(&crate::subtitles::caption_spans(&cues(cues_json)))
}

/// The cue an added one at `ms` follows: the last starting at or before it (0 for none).
#[wasm_bindgen(js_name = subtitleBefore)]
pub fn subtitle_before(cues_json: &str, ms: f64) -> u32 {
    crate::subtitles::before(&cues(cues_json), ms as i64)
}
