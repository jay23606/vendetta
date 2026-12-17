//! Uploads for the iOS kit, through UniFFI: the limits, and one upload's
//! course (`KitUpload`), whose calls say what the app does next.
use crate::upload::{self, Upload, UploadStep};
use std::sync::{Arc, Mutex};

/// What uploads may be, in bytes and milliseconds.
#[derive(uniffi::Record)]
pub struct KitUploadLimits {
    pub max_upload: i64,
    pub max_inline: i64,
    pub max_message_uploads: i64,
    pub max_chunk: i64,
    pub reply_ms: u32,
    pub reconnect_ms: u32,
    /// Why an upload stopped when no connection came back in time.
    pub dropped: String,
}

#[uniffi::export]
pub fn upload_limits() -> KitUploadLimits {
    KitUploadLimits {
        max_upload: upload::MAX_UPLOAD,
        max_inline: upload::MAX_INLINE,
        max_message_uploads: upload::MAX_MESSAGE_UPLOADS,
        max_chunk: upload::MAX_CHUNK,
        reply_ms: upload::REPLY_MS,
        reconnect_ms: upload::RECONNECT_MS,
        dropped: upload::DROPPED.to_owned(),
    }
}

#[uniffi::export]
pub fn upload_cancel_frame(id: String) -> String {
    upload::cancel_frame(&id)
}

/// One upload under way.
#[derive(uniffi::Object)]
pub struct KitUpload {
    upload: Mutex<Upload>,
    first: UploadStep,
}

impl KitUpload {
    fn with<T>(&self, f: impl FnOnce(&mut Upload) -> T) -> T {
        f(&mut self.upload.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[uniffi::export]
impl KitUpload {
    #[uniffi::constructor]
    pub fn new(
        id: String,
        kind: String,
        mime: String,
        size: i64,
        file_name: Option<String>,
        now_ms: i64,
    ) -> Arc<KitUpload> {
        let (upload, first) = Upload::new(&id, &kind, &mime, size, file_name.as_deref(), now_ms);
        Arc::new(KitUpload {
            upload: Mutex::new(upload),
            first,
        })
    }

    /// The first step: asking where it stands.
    pub fn first(&self) -> UploadStep {
        self.first.clone()
    }

    /// How much Vendetta holds, as its last answer said.
    pub fn received(&self) -> i64 {
        self.with(|u| u.received)
    }

    /// Vendetta's answer, none when none came; `now_ms` the app's clock.
    pub fn status(&self, frame: Option<String>, now_ms: i64) -> UploadStep {
        self.with(|u| u.status(frame.as_deref(), now_ms))
    }

    pub fn piece(&self, offset: i64, length: i64, data: String) -> UploadStep {
        self.with(|u| u.piece(offset, length, &data))
    }

    pub fn resume(&self) -> UploadStep {
        self.with(Upload::resume)
    }
}

/// A video's type as the server takes it, from its file name and type; none
/// for one that goes as a file.
#[uniffi::export]
pub fn upload_video_mime(name: &str, mime: &str) -> Option<String> {
    upload::video_mime(name, mime).map(str::to_owned)
}
