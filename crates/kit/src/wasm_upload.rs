//! Uploads for the web client: the limits, and one upload's course
//! (`Upload`), whose calls answer with what to do next as JSON
//! (`crates/kit/src/upload.rs`'s `Step`).
use crate::upload::{self, Upload};
use wasm_bindgen::prelude::*;

fn json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// `{maxUpload, maxInline, maxMessageUploads, maxChunk, replyMs, reconnectMs, dropped}`.
#[wasm_bindgen(js_name = uploadLimits)]
pub fn upload_limits() -> String {
    json(&serde_json::json!({
        "maxUpload": upload::MAX_UPLOAD,
        "maxInline": upload::MAX_INLINE,
        "maxMessageUploads": upload::MAX_MESSAGE_UPLOADS,
        "maxChunk": upload::MAX_CHUNK,
        "replyMs": upload::REPLY_MS,
        "reconnectMs": upload::RECONNECT_MS,
        "dropped": upload::DROPPED,
    }))
}

/// The frame that removes an upload from the server.
#[wasm_bindgen(js_name = uploadCancelFrame)]
pub fn upload_cancel_frame(id: &str) -> String {
    upload::cancel_frame(id)
}

#[wasm_bindgen(js_name = uploadVideoMime)]
pub fn upload_video_mime(name: &str, mime: &str) -> Option<String> {
    upload::video_mime(name, mime).map(str::to_owned)
}

#[wasm_bindgen(js_name = uploadUploads)]
pub fn upload_uploads(kind: &str, size: f64) -> bool {
    upload::uploads(kind, size as i64)
}

#[wasm_bindgen(js_name = Upload)]
pub struct WebUpload {
    upload: Upload,
    first: String,
}

#[wasm_bindgen(js_class = Upload)]
impl WebUpload {
    #[wasm_bindgen(constructor)]
    pub fn new(
        id: &str,
        kind: &str,
        mime: &str,
        size: f64,
        file_name: Option<String>,
        now_ms: f64,
    ) -> WebUpload {
        let (upload, first) = Upload::new(
            id,
            kind,
            mime,
            size as i64,
            file_name.as_deref(),
            now_ms as i64,
        );
        WebUpload {
            upload,
            first: json(&first),
        }
    }

    pub fn first(&self) -> String {
        self.first.clone()
    }

    pub fn received(&self) -> f64 {
        self.upload.received as f64
    }

    /// Vendetta's answer, none when none came; `now_ms` the app's clock.
    pub fn status(&mut self, frame: Option<String>, now_ms: f64) -> String {
        json(&self.upload.status(frame.as_deref(), now_ms as i64))
    }

    pub fn piece(&mut self, offset: f64, length: f64, data: &str) -> String {
        json(&self.upload.piece(offset as i64, length as i64, data))
    }

    pub fn resume(&mut self) -> String {
        json(&self.upload.resume())
    }
}
