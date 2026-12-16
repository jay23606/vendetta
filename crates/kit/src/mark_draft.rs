//! The owner's unsent marks on one reply's media: their numbering across the
//! reply, the pictures that show them, every check Vendetta makes before it
//! takes them, and which messages make one reply. As the iOS app did it.
use crate::marks::{self, KitPoint, KitRect};
use crate::subtitles::{self, KitCue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use vendetta_app_wire::{BlobRef, Mark};

pub const MAX_MARKS: usize = 20;
pub const MAX_PICTURES: usize = 10;

/// A mark as the editor holds it: the wire's fields, the editor's handle,
/// its order of creation, and whether its note is spoken.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DraftMark {
    pub id: String,
    pub seq: u32,
    #[serde(default)]
    pub spoken: bool,
    #[serde(flatten)]
    pub mark: Mark,
}

/// The frame a mark on a time is drawn on.
pub fn frame_ms(mark: &Mark) -> Option<u32> {
    mark.at_ms.or(mark.start_ms)
}

fn is_cue(mark: &Mark) -> bool {
    mark.track.is_some() && mark.cue.is_some()
}

/// Numbered across the reply: by media in the order shown (`blobs`), then
/// time, then creation; a video's cue marks after its other marks, as made.
/// Sorts `marks` and sets each number.
pub fn renumber(blobs: &[String], marks: &mut [DraftMark]) {
    let place = |blob: &str| blobs.iter().position(|b| b == blob).unwrap_or(usize::MAX);
    marks.sort_by(|a, b| {
        let (ca, cb) = (is_cue(&a.mark), is_cue(&b.mark));
        place(&a.mark.blob)
            .cmp(&place(&b.mark.blob))
            .then(ca.cmp(&cb))
            .then_with(|| {
                if ca {
                    std::cmp::Ordering::Equal
                } else {
                    frame_ms(&a.mark)
                        .unwrap_or(0)
                        .cmp(&frame_ms(&b.mark).unwrap_or(0))
                }
            })
            .then(a.seq.cmp(&b.seq))
    });
    for (index, mark) in marks.iter_mut().enumerate() {
        mark.mark.number = index as u32 + 1;
    }
}

/// One picture sent with marks: a photo, or one video frame, and the numbers it shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct KitMarkPicture {
    pub blob: String,
    /// The frame, for a video.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u32>,
    pub numbers: Vec<u32>,
}

fn has_region(mark: &Mark) -> bool {
    mark.rect.is_some() || mark.stroke.is_some()
}

/// The pictures to send: one per photo with marks, and one per video frame
/// with a region or a frame mark. A segment without a region joins its first
/// frame's picture when there is one. Cue marks and marks on `audio` have none.
pub fn pictures(marks: &[Mark], audio: &[String]) -> Vec<KitMarkPicture> {
    let marks: Vec<&Mark> = marks
        .iter()
        .filter(|m| !is_cue(m) && !audio.contains(&m.blob))
        .collect();
    let mut pictures: Vec<KitMarkPicture> = Vec::new();
    let find = |pictures: &[KitMarkPicture], mark: &Mark| {
        pictures
            .iter()
            .position(|p| p.blob == mark.blob && p.time_ms == frame_ms(mark))
    };
    for mark in &marks {
        let wants_own = has_region(mark) || mark.at_ms.is_some();
        if let Some(index) = find(&pictures, mark) {
            pictures[index].numbers.push(mark.number);
        } else if wants_own {
            pictures.push(KitMarkPicture {
                blob: mark.blob.clone(),
                time_ms: frame_ms(mark),
                numbers: vec![mark.number],
            });
        }
    }
    // A segment counted before its frame's picture appeared.
    for mark in &marks {
        if has_region(mark) || mark.at_ms.is_some() || mark.start_ms.is_none() {
            continue;
        }
        if let Some(index) = find(&pictures, mark)
            && !pictures[index].numbers.contains(&mark.number)
        {
            pictures[index].numbers.push(mark.number);
            pictures[index].numbers.sort_unstable();
        }
    }
    // Over the bound, frame marks without a region go without a picture first.
    while pictures.len() > MAX_PICTURES {
        let regionless = pictures.iter().rposition(|picture| {
            marks
                .iter()
                .filter(|m| picture.numbers.contains(&m.number))
                .all(|m| !has_region(m))
        });
        let Some(index) = regionless else { break };
        pictures.remove(index);
    }
    pictures
}

fn region_valid(mark: &Mark) -> bool {
    if let Some(rect) = &mark.rect {
        return marks::rect_valid(KitRect {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
        });
    }
    if let Some(stroke) = &mark.stroke {
        let points: Vec<KitPoint> = stroke
            .points
            .iter()
            .map(|[x, y]| KitPoint { x: *x, y: *y })
            .collect();
        return marks::stroke_valid(stroke.width, &points);
    }
    true
}

fn is_audio_file(blob: &BlobRef) -> bool {
    blob.mime.starts_with("audio/") && blob.id.starts_with("m-")
}

/// Why the marks can't be sent as they are, else none. `media` are the
/// reply's blobs; `cues` the loaded cues of their tracks. A video or sound
/// Vendetta gave no length takes any time.
pub fn problem(
    marks: &[DraftMark],
    media: &[BlobRef],
    cues: &BTreeMap<String, Vec<KitCue>>,
) -> Option<String> {
    if marks.is_empty() {
        return Some("Add a mark first.".to_owned());
    }
    if marks.len() > MAX_MARKS {
        return Some(format!("At most {MAX_MARKS} marks."));
    }
    for draft in marks {
        let mark = &draft.mark;
        let n = mark.number;
        let Some(blob) = media.iter().find(|b| b.id == mark.blob) else {
            return Some(format!("Mark {n} is on media that is gone."));
        };
        if marks::note_length(&mark.note) > marks::MAX_NOTE {
            return Some(format!(
                "Mark {n}'s note is longer than {} characters.",
                marks::MAX_NOTE
            ));
        }
        if marks::has_control(&mark.note) {
            return Some(format!("Mark {n}'s note has a control character."));
        }
        if !region_valid(mark) {
            return Some(format!("Mark {n} is outside the picture."));
        }
        if let Some(track) = mark.track.as_deref()
            && mark.cue.is_some()
        {
            let loaded = cues.get(track).map(Vec::as_slice);
            if let Some(problem) = subtitles::cue_problem(mark, blob, loaded, draft.spoken) {
                return Some(problem);
            }
            continue;
        }
        let audio = is_audio_file(blob);
        if blob.mime.starts_with("video/") || audio {
            if audio && has_region(mark) {
                return Some(format!("Mark {n}: an audio mark is a time or a segment."));
            }
            let duration = blob.duration_ms.unwrap_or(u32::MAX);
            match (mark.at_ms, mark.start_ms, mark.end_ms) {
                (Some(at), _, _) => {
                    if at > duration {
                        return Some(format!("Mark {n} is past the video's end."));
                    }
                }
                (None, Some(start), Some(end)) => {
                    if end > duration || start >= end {
                        return Some(format!("Mark {n}'s segment must end after it starts."));
                    }
                }
                _ => return Some(format!("Mark {n} needs a time.")),
            }
        } else {
            if mark.at_ms.is_some() || mark.start_ms.is_some() {
                return Some(format!("Mark {n} can't have a time on a photo."));
            }
            if !has_region(mark) {
                return Some(format!("Mark {n} needs a place on the photo."));
            }
        }
    }
    let wire: Vec<Mark> = marks.iter().map(|m| m.mark.clone()).collect();
    let audio: Vec<String> = media
        .iter()
        .filter(|b| is_audio_file(b))
        .map(|b| b.id.clone())
        .collect();
    if pictures(&wire, &audio).len() > MAX_PICTURES {
        return Some(format!(
            "At most {MAX_PICTURES} marked pictures: mark fewer frames."
        ));
    }
    subtitles::send_problem(&wire, media, cues)
}

/// What grouping needs of one message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct GroupMessage {
    pub id: String,
    /// Its sender, as the app names it.
    pub from: String,
    /// A history copy.
    #[serde(default)]
    pub history: bool,
    /// `text`, `image`, `video`, `album`, `audio`, …
    pub kind: String,
    #[serde(default)]
    pub text: String,
    /// It holds a photo, video, or audio file marks can go on.
    #[serde(default)]
    pub markable: bool,
}

/// Each message's group: the ID of its reply's first message. A live reply
/// comes as its text message, then its photos, videos, and audio files as
/// messages of their own: those, media alone from the same sender right after
/// it, join it (an audio message's text is its link's label). Anything else
/// starts the next group: a message with text (progress, another reply),
/// another sender, or a history copy, which holds its own media.
pub fn groups(messages: &[GroupMessage]) -> Vec<String> {
    let mut groups = Vec::with_capacity(messages.len());
    let mut group: Option<(&str, &str)> = None;
    let mut open = false;
    for message in messages {
        let media_alone = !message.history
            && message.markable
            && (message.kind == "audio"
                || (matches!(message.kind.as_str(), "image" | "video" | "album")
                    && message.text.trim().is_empty()));
        let joins = open && media_alone && group.is_some_and(|(_, sender)| sender == message.from);
        if !joins {
            group = Some((&message.id, &message.from));
        }
        groups.push(group.map_or_else(|| message.id.clone(), |(id, _)| id.to_owned()));
        // A history copy holds its reply whole: nothing after joins it.
        open = !message.history;
    }
    groups
}
