//! The owner's videos and large files, uploaded in pieces before the message
//! that names them (docs/app-protocol.md "Uploads"), as both apps upload: which
//! attachments upload, the limits, and one upload's course (`Upload`), piece
//! by piece from what Vendetta says it holds. The app sends, reads the file
//! and waits; each answer tells it what to do next (`UploadStep`).
//! Cases: `fixtures/kit/upload.json`.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// An uploaded video's or file's most bytes.
pub const MAX_UPLOAD: i64 = 256 * 1024 * 1024;
/// A file's most bytes sent inline, in the message itself; larger ones upload.
pub const MAX_INLINE: i64 = 20 * 1024 * 1024;
/// Most bytes a message's uploads carry together.
pub const MAX_MESSAGE_UPLOADS: i64 = 1024 * 1024 * 1024;
/// A piece's most bytes, whatever the server asks for.
pub const MAX_CHUNK: i64 = 4 * 1024 * 1024;
/// How long one answer may take before the connection is taken as gone.
pub const REPLY_MS: u32 = 120_000;
/// How long to wait for a connection to come back before giving up.
pub const RECONNECT_MS: u32 = 120_000;
/// Answers in a row that hold no more than the one before, after which it fails.
const STALLS: u32 = 3;

pub const NOT_TAKEN: &str = "Vendetta didn't take the file.";
/// Why an upload stopped when no connection came back in time.
pub const DROPPED: &str =
    "The connection dropped while it uploaded. Send it again to go on from there.";

/// Whether an attachment uploads before its message: a video, or a file too
/// large to go inline.
pub fn uploads(kind: &str, size: i64) -> bool {
    kind == "video" || (kind == "document" && size > MAX_INLINE)
}

/// The type a file goes as video with (`video/mp4` or `video/quicktime`),
/// by its type, else by its name when the type says nothing; none when it
/// can't go as one.
pub fn video_mime(name: &str, mime: &str) -> Option<&'static str> {
    match mime.to_ascii_lowercase().as_str() {
        "video/mp4" | "video/x-m4v" => Some("video/mp4"),
        "video/quicktime" => Some("video/quicktime"),
        "" | "application/octet-stream" => {
            let ext = name
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase());
            match ext.as_deref() {
                Some("mp4" | "m4v") => Some("video/mp4"),
                Some("mov") => Some("video/quicktime"),
                _ => None,
            }
        }
        _ => None,
    }
}

/// An `upload_status` frame, as the wire has it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Status {
    received: i64,
    size: i64,
    complete: bool,
    chunk: i64,
    message: Option<String>,
}

/// What the app does next for an upload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum UploadStep {
    /// Sends the frame (JSON) and waits up to `REPLY_MS` for its status.
    Send {
        frame: String,
    },
    /// Reads `length` bytes from `offset` and hands them to `piece`.
    Read {
        offset: i64,
        length: i64,
    },
    /// The connection went: waits up to `RECONNECT_MS` for one, then `resume`.
    Reconnect,
    /// Vendetta holds it whole, checked.
    Done,
    Failed {
        message: String,
    },
}

/// One upload under way.
#[derive(Clone, Debug)]
pub struct Upload {
    id: String,
    size: i64,
    start: Value,
    /// How much Vendetta holds, as its last answer said.
    pub received: i64,
    restarted: bool,
    /// The answer is to the piece that ends the file: a refusal is Vendetta's check.
    last: bool,
    /// Answers to pieces that brought no more bytes, in a row.
    stalled: u32,
    held: i64,
    /// The answer awaited is to a piece, not to `upload_start`.
    chunked: bool,
    /// When Vendetta last held more than before (ms, the app's clock).
    progress_ms: i64,
    /// A resume came since then: the next silence past `RECONNECT_MS` fails it.
    resumed: bool,
}

impl Upload {
    /// An upload of `size` bytes as `id`, and its first step: asking where it stands.
    pub fn new(
        id: &str,
        kind: &str,
        mime: &str,
        size: i64,
        file_name: Option<&str>,
        now_ms: i64,
    ) -> (Upload, UploadStep) {
        let mut start =
            json!({"type": "upload_start", "upload": id, "kind": kind, "mime": mime, "size": size});
        if let Some(name) = file_name {
            start["file_name"] = json!(name);
        }
        let upload = Upload {
            id: id.to_owned(),
            size,
            start,
            received: 0,
            restarted: false,
            last: false,
            stalled: 0,
            held: -1,
            chunked: false,
            progress_ms: now_ms,
            resumed: false,
        };
        let step = upload.ask();
        (upload, step)
    }

    fn ask(&self) -> UploadStep {
        UploadStep::Send {
            frame: self.start.to_string(),
        }
    }

    fn fail(message: &str) -> UploadStep {
        UploadStep::Failed {
            message: message.to_owned(),
        }
    }

    /// Vendetta's answer to what was sent, as the `upload_status` frame's
    /// JSON; none when none came: offline, dropped, or too slow. `now_ms` is
    /// the app's clock: silence after a resume, `RECONNECT_MS` since Vendetta
    /// last held more, fails it with `DROPPED`, to send again.
    pub fn status(&mut self, frame: Option<&str>, now_ms: i64) -> UploadStep {
        let chunked = std::mem::take(&mut self.chunked);
        let Some(status) = frame.and_then(|f| serde_json::from_str::<Status>(f).ok()) else {
            if self.resumed && now_ms - self.progress_ms >= i64::from(RECONNECT_MS) {
                return Self::fail(DROPPED);
            }
            return UploadStep::Reconnect;
        };
        if let Some(message) = status.message {
            if self.last || self.restarted {
                return UploadStep::Failed { message };
            }
            // Vendetta no longer holds it: once more from the start.
            self.restarted = true;
            self.last = false;
            self.received = 0;
            return self.ask();
        }
        if status.received > self.held.max(self.received) {
            self.progress_ms = now_ms;
            self.resumed = false;
        }
        self.received = status.received.min(self.size);
        if status.complete {
            return UploadStep::Done;
        }
        if status.received >= self.size || status.size != self.size {
            return Self::fail(NOT_TAKEN);
        }
        self.stalled = if chunked && status.received == self.held {
            self.stalled + 1
        } else {
            0
        };
        self.held = status.received;
        if self.stalled >= STALLS {
            return Self::fail(NOT_TAKEN);
        }
        let asked = if status.chunk > 0 {
            status.chunk
        } else {
            MAX_CHUNK
        };
        let length = asked.min(MAX_CHUNK).min(self.size - status.received);
        UploadStep::Read {
            offset: status.received,
            length,
        }
    }

    /// The piece `Read` asked for, as base64: it goes.
    pub fn piece(&mut self, offset: i64, length: i64, data: &str) -> UploadStep {
        self.last = offset + length == self.size;
        self.chunked = true;
        UploadStep::Send {
            frame:
                json!({"type": "upload_chunk", "upload": self.id, "offset": offset, "data": data})
                    .to_string(),
        }
    }

    /// A connection is back: what Vendetta holds may differ, so it asks first.
    pub fn resume(&mut self) -> UploadStep {
        self.last = false;
        self.chunked = false;
        self.stalled = 0;
        self.held = -1;
        self.resumed = true;
        self.ask()
    }
}

/// The frame that removes an upload from Vendetta: its message was
/// accepted, or the owner removed it.
pub fn cancel_frame(id: &str) -> String {
    json!({"type": "upload_cancel", "upload": id}).to_string()
}
