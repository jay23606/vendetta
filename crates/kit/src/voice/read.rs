//! Reading a reply aloud with the server's voice: what it reads, and the
//! timeline of its pieces as they arrive (each its own recording, played after
//! the one before), where a seek lands, and what follows a piece's end. The
//! app plays the pieces; this decides. Times are seconds. Cases:
//! `fixtures/kit/voice_read.json`.
use crate::models::Message;
use serde::{Deserialize, Serialize};

/// What the server reads of a message: a turn's responses without its
/// thinking, else its text. The device's own voice reads the prose instead.
pub fn narration_text(message: &Message) -> String {
    match &message.responses {
        Some(responses) if !responses.is_empty() => message.said().join("\n\n"),
        _ => message.text.clone(),
    }
}

/// Where the reading is, for the player.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct ReadPosition {
    pub elapsed: f64,
    /// The whole reading's length: while pieces are still coming, the
    /// server's estimate when it is longer than those received; none while
    /// nothing is measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    /// 0 to 1.
    pub progress: f64,
}

/// What the app does next with the pieces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum ReadStep {
    /// Nothing changes.
    Stay,
    /// Plays `piece` from `offset` seconds (unless paused), pausing any other.
    Play { piece: u32, offset: f64 },
    /// Waits at the end of what came for the next piece, pausing any other.
    Wait,
    /// The whole reading was heard.
    Finish,
    /// No piece came: the device's own voice reads it.
    FallBack,
}

/// The server's reading, piece by piece.
#[derive(Clone, Debug, Default)]
pub struct ReadTimeline {
    /// Each piece's length once known.
    pieces: Vec<Option<f64>>,
    /// The piece playing; past the last while the next has yet to arrive.
    index: usize,
    /// No more pieces will arrive.
    complete: bool,
    /// The whole reading's length as the server last estimated it.
    estimate: Option<f64>,
}

impl ReadTimeline {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn count(&self) -> u32 {
        self.pieces.len() as u32
    }

    /// The piece playing, none while waiting for the next.
    pub fn piece(&self) -> Option<u32> {
        (self.index < self.pieces.len()).then_some(self.index as u32)
    }

    pub fn waiting(&self) -> bool {
        self.index >= self.pieces.len()
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    /// A piece arrived, its length if known, with the server's latest
    /// estimate of the whole: it plays at once when it is the first, or when
    /// playback was waiting for it.
    pub fn received(&mut self, duration: Option<f64>, estimate: Option<f64>) -> ReadStep {
        if estimate.is_some() {
            self.estimate = estimate;
        }
        self.pieces.push(duration);
        if self.index == self.pieces.len() - 1 {
            ReadStep::Play {
                piece: self.index as u32,
                offset: 0.0,
            }
        } else {
            ReadStep::Stay
        }
    }

    /// A piece's length, once the app measured it.
    pub fn measured(&mut self, piece: u32, duration: f64) {
        if let Some(slot) = self.pieces.get_mut(piece as usize) {
            *slot = duration.is_finite().then_some(duration);
        }
    }

    /// Every piece has come: the reading ends if it waited for more, and
    /// falls back to the device's voice if none came.
    pub fn done(&mut self) -> ReadStep {
        self.complete = true;
        if self.pieces.is_empty() {
            ReadStep::FallBack
        } else if self.waiting() {
            ReadStep::Finish
        } else {
            ReadStep::Stay
        }
    }

    /// `piece` played to its end: the next plays, or the reading waits for
    /// it, or ends. A piece no longer playing is ignored.
    pub fn ended(&mut self, piece: u32) -> ReadStep {
        if piece as usize != self.index || self.waiting() {
            return ReadStep::Stay;
        }
        self.index += 1;
        if self.index < self.pieces.len() {
            ReadStep::Play {
                piece: self.index as u32,
                offset: 0.0,
            }
        } else if self.complete {
            ReadStep::Finish
        } else {
            ReadStep::Wait
        }
    }

    fn received_seconds(&self) -> f64 {
        self.pieces.iter().map(|d| d.unwrap_or(0.0)).sum()
    }

    fn start(&self, piece: usize) -> f64 {
        self.pieces[..piece.min(self.pieces.len())]
            .iter()
            .map(|d| d.unwrap_or(0.0))
            .sum()
    }

    /// Where the reading is, `current` seconds into the piece playing.
    pub fn position(&self, current: f64) -> ReadPosition {
        let received = self.received_seconds();
        let elapsed = if self.waiting() {
            received
        } else {
            self.start(self.index) + current
        };
        // Until every piece has come and been measured, the estimate stands for the rest.
        let exact = self.complete && self.pieces.iter().all(Option::is_some);
        let total = if exact {
            received
        } else {
            received.max(self.estimate.unwrap_or(0.0))
        };
        ReadPosition {
            elapsed,
            duration: (total > 0.0).then_some(total),
            progress: if total > 0.0 {
                (elapsed / total).min(1.0)
            } else {
                0.0
            },
        }
    }

    /// Goes to `seconds` into the whole reading, across pieces, no further
    /// than the audio arrived so far; at its end while more is coming, it
    /// waits there for the next piece.
    pub fn seek(&mut self, seconds: f64) -> ReadStep {
        if self.pieces.is_empty() {
            return ReadStep::Stay;
        }
        let target = seconds.clamp(0.0, self.received_seconds());
        let mut piece = 0;
        let mut start = 0.0;
        while piece < self.pieces.len() - 1 {
            match self.pieces[piece] {
                Some(length) if target >= start + length => {
                    start += length;
                    piece += 1;
                }
                _ => break,
            }
        }
        let offset = target - start;
        if !self.complete && self.pieces[piece].is_some_and(|length| offset >= length) {
            self.index = self.pieces.len();
            return ReadStep::Wait;
        }
        self.index = piece;
        ReadStep::Play {
            piece: piece as u32,
            offset,
        }
    }

    /// Moves by `delta` seconds from `current` seconds into the piece playing.
    pub fn skip(&mut self, delta: f64, current: f64) -> ReadStep {
        let at = self.position(current).elapsed;
        self.seek(at + delta)
    }

    /// Goes to a fraction of the whole reading.
    pub fn seek_fraction(&mut self, fraction: f64, current: f64) -> ReadStep {
        match self.position(current).duration {
            Some(duration) => self.seek(duration * fraction.clamp(0.0, 1.0)),
            None => ReadStep::Stay,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// Each case is a script of calls on one timeline and what each returned.
    #[test]
    fn timelines_play_as_the_apps_played() {
        let path = std::path::Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("../../fixtures/kit/voice_read.json");
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for case in fixture["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let mut timeline = ReadTimeline::new();
            for (n, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                let num = |k: &str| step[k].as_f64();
                let got = match step["call"].as_str().unwrap() {
                    "received" => {
                        serde_json::to_value(timeline.received(num("duration"), num("estimate")))
                    }
                    "measured" => {
                        timeline.measured(
                            step["piece"].as_u64().unwrap() as u32,
                            num("duration").unwrap(),
                        );
                        Ok(Value::Null)
                    }
                    "done" => serde_json::to_value(timeline.done()),
                    "ended" => {
                        serde_json::to_value(timeline.ended(step["piece"].as_u64().unwrap() as u32))
                    }
                    "position" => serde_json::to_value(timeline.position(num("current").unwrap())),
                    "seek" => serde_json::to_value(timeline.seek(num("seconds").unwrap())),
                    "skip" => serde_json::to_value(
                        timeline.skip(num("delta").unwrap(), num("current").unwrap()),
                    ),
                    "fraction" => serde_json::to_value(
                        timeline.seek_fraction(num("fraction").unwrap(), num("current").unwrap()),
                    ),
                    other => panic!("{other}"),
                }
                .unwrap();
                if let Some(want) = step.get("want") {
                    assert_eq!(&got, want, "{name}, step {n}");
                }
            }
        }
    }
}
