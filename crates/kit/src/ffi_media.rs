//! Streamed media for the iOS kit, through UniFFI: `media_result` grants,
//! the grants a device holds (`KitMediaGrants`), and kept copies.
use crate::media::{self, RangeAnswer, StreamFailure, StreamGrant};
use std::sync::{Arc, Mutex};

/// A `media_result`: the request it answers and its grant.
#[derive(uniffi::Record)]
pub struct KitMediaResult {
    pub request: String,
    pub grant: StreamGrant,
}

#[uniffi::export]
pub fn media_parse_result(
    frame: String,
    endpoint: Option<String>,
    now_ms: i64,
) -> Option<KitMediaResult> {
    let value = serde_json::from_str(&frame).ok()?;
    media::parse_result(&value, endpoint.as_deref(), now_ms)
        .map(|(request, grant)| KitMediaResult { request, grant })
}

#[uniffi::export]
pub fn media_resolve(path: String, endpoint: Option<String>) -> Option<String> {
    media::resolve(&path, endpoint.as_deref())
}

#[uniffi::export]
pub fn media_stream_failure(status: Option<u16>, decode_error: bool) -> StreamFailure {
    media::stream_failure(status, decode_error)
}

/// A kept copy: its blob, size, and when a player last used it (Unix ms).
#[derive(uniffi::Record)]
pub struct KitKeptCopy {
    pub id: String,
    pub bytes: i64,
    pub used_ms: i64,
}

#[uniffi::export]
pub fn media_evictions(copies: Vec<KitKeptCopy>, cap: i64, keep: Vec<String>) -> Vec<String> {
    let copies: Vec<(String, i64, i64)> = copies
        .into_iter()
        .map(|c| (c.id, c.bytes, c.used_ms))
        .collect();
    media::evictions(&copies, cap, &keep)
}

#[uniffi::export]
pub fn media_whole(bytes: i64, size: i64) -> bool {
    media::whole(bytes, size)
}

#[uniffi::export]
pub fn media_range_answer(status: u16, content_range: Option<String>, offset: i64) -> RangeAnswer {
    media::range_answer(status, content_range.as_deref(), offset)
}

#[uniffi::export]
pub fn media_backoff(failures: u32) -> f64 {
    media::backoff(failures)
}

#[uniffi::export]
pub fn media_refresh_delay(expires_ms: i64, now_ms: i64) -> i64 {
    media::refresh_delay(expires_ms, now_ms)
}

#[uniffi::export]
pub fn media_kept_cap() -> i64 {
    media::KEPT_CAP
}

#[uniffi::export]
pub fn media_download_tries() -> u32 {
    media::DOWNLOAD_TRIES
}

#[uniffi::export]
pub fn media_frames_per_second(rate: Option<f64>) -> f64 {
    media::frames_per_second(rate)
}

/// What a device does to stream a blob.
#[derive(uniffi::Enum)]
pub enum KitMediaNeed {
    Have {
        grant: StreamGrant,
    },
    /// Ask Vendetta, then `settle` with this scope.
    Ask {
        scope: String,
    },
}

/// The grants this device holds.
#[derive(uniffi::Object)]
pub struct KitMediaGrants {
    grants: Mutex<media::Grants>,
}

impl KitMediaGrants {
    fn with<T>(&self, f: impl FnOnce(&mut media::Grants) -> T) -> T {
        f(&mut self.grants.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[uniffi::export]
impl KitMediaGrants {
    #[uniffi::constructor]
    pub fn new() -> Arc<KitMediaGrants> {
        Arc::new(KitMediaGrants {
            grants: Mutex::new(media::Grants::default()),
        })
    }

    pub fn held(
        &self,
        endpoint: String,
        epoch: String,
        blob: String,
        now_ms: i64,
    ) -> Option<StreamGrant> {
        self.with(|g| g.held(&endpoint, &epoch, &blob, now_ms))
    }

    pub fn need(
        &self,
        endpoint: String,
        epoch: String,
        blob: String,
        renew: bool,
        now_ms: i64,
    ) -> KitMediaNeed {
        match self.with(|g| g.need(&endpoint, &epoch, &blob, renew, now_ms)) {
            media::Need::Have(grant) => KitMediaNeed::Have { grant },
            media::Need::Ask { scope } => KitMediaNeed::Ask { scope },
        }
    }

    pub fn settle(&self, scope: String, blob: String, grant: StreamGrant) {
        self.with(|g| g.settle(&scope, &blob, &grant));
    }

    pub fn drop_url(&self, blob: String) {
        self.with(|g| g.drop_url(&blob));
    }

    /// The blobs gone in the current scope, for views to look up.
    pub fn gone(&self, endpoint: String, epoch: String) -> Vec<String> {
        self.with(|g| g.gone(&endpoint, &epoch))
    }

    pub fn clear(&self) {
        self.with(media::Grants::clear);
    }
}

/// What a track shows over the whole video: computed once when it loads.
#[uniffi::export]
pub fn subtitle_caption_spans(
    cues: Vec<crate::subtitles::KitCue>,
) -> Vec<crate::subtitles::CaptionSpan> {
    crate::subtitles::caption_spans(&cues)
}

/// The cue an added one at `ms` follows: the last starting at or before it (0 for none).
#[uniffi::export]
pub fn subtitle_before(cues: Vec<crate::subtitles::KitCue>, ms: i64) -> u32 {
    crate::subtitles::before(&cues, ms)
}
