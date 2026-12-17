//! Streamed media as both apps hold it: what a `media_result` grants, its
//! URL on the endpoint's origin, which grants a device keeps (`Grants`),
//! what a player's failure means, and which kept copies of videos stay.
//! Cases: `fixtures/kit/media.json`.
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

/// What `media` granted: a URL to stream from, or why not.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum StreamGrant {
    Url {
        url: String,
        expires: i64,
    },
    /// Removed from Vendetta's store: it never comes back.
    Gone {
        message: String,
    },
    Refused {
        message: String,
    },
}

/// A grant is asked for again this long before it expires.
pub const MARGIN_MS: i64 = 5 * 60_000;
/// How long a grant without `expires_ms` lasts.
const LIFETIME_MS: i64 = 3_600_000;
pub const UNPLAYABLE: &str = "This video can't be played.";
/// What a blob that is no longer kept reads, wherever it shows.
pub const NO_LONGER_KEPT: &str = "No longer kept";

fn scheme(text: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = text.split_once("://")?;
    (!scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))
    .then_some((scheme, rest))
}

/// A path on the endpoint's origin: `wss://` as `https://`, `ws://` as
/// `http://`. An absolute http(s) or file URL stays as it is.
pub fn resolve(path: &str, endpoint: Option<&str>) -> Option<String> {
    if let Some((given, _)) = scheme(path)
        && ["http", "https", "file"].contains(&given.to_ascii_lowercase().as_str())
    {
        return Some(path.to_owned());
    }
    let (given, rest) = scheme(endpoint?)?;
    let scheme = match given.to_ascii_lowercase().as_str() {
        "wss" | "https" => "https",
        "ws" | "http" => "http",
        _ => return None,
    };
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|host| !host.is_empty())?;
    let path = path.strip_prefix('/').unwrap_or(path);
    Some(format!("{scheme}://{host}/{path}"))
}

/// A `media_result` frame: its request and grant, the URL resolved against
/// the endpoint. One without `expires_ms` lasts an hour from `now`.
pub fn parse_result(
    frame: &Value,
    endpoint: Option<&str>,
    now: i64,
) -> Option<(String, StreamGrant)> {
    if frame.get("type").and_then(Value::as_str) != Some("media_result") {
        return None;
    }
    let request = frame.get("request")?.as_str()?.to_owned();
    let url = (frame.get("ok").and_then(Value::as_bool) == Some(true))
        .then(|| frame.get("url").and_then(Value::as_str))
        .flatten()
        .and_then(|path| resolve(path, endpoint));
    if let Some(url) = url {
        let expires = frame
            .get("expires_ms")
            .and_then(Value::as_f64)
            .filter(|ms| ms.is_finite())
            .map_or(now + LIFETIME_MS, |ms| ms as i64);
        return Some((request, StreamGrant::Url { url, expires }));
    }
    let message = frame
        .get("message")
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty())
        .unwrap_or(UNPLAYABLE)
        .to_owned();
    let grant = if frame.get("gone").and_then(Value::as_bool) == Some(true) {
        StreamGrant::Gone { message }
    } else {
        StreamGrant::Refused { message }
    };
    Some((request, grant))
}

/// Whether a grant can still be handed out: more than the margin left.
pub fn fresh(grant: &StreamGrant, now: i64) -> bool {
    matches!(grant, StreamGrant::Url { expires, .. } if expires - now > MARGIN_MS)
}

/// When to ask for the next URL: the margin before it expires, never
/// sooner than a minute, so a clock ahead of the server's never asks again
/// at once, forever.
pub fn refresh_delay(expires: i64, now: i64) -> i64 {
    (expires - MARGIN_MS - now).max(60_000)
}

/// What a device does to stream a blob.
#[derive(Clone, Debug, PartialEq)]
pub enum Need {
    /// What it holds answers.
    Have(StreamGrant),
    /// It asks Vendetta; `scope` goes back with the answer to `Grants::settle`.
    Ask { scope: String },
}

/// The grants a device holds, for one server in one lifetime: a URL another
/// server granted, or the same one before it restarted, is no good.
#[derive(Debug, Default)]
pub struct Grants {
    scope: String,
    grants: HashMap<String, StreamGrant>,
}

impl Grants {
    /// Another server or another lifetime of it: nothing it granted is kept.
    fn scoped(&mut self, endpoint: &str, epoch: &str) {
        let scope = format!("{endpoint}\n{epoch}");
        if scope != self.scope {
            self.scope = scope;
            self.grants.clear();
        }
    }

    /// The grant held for a blob, without asking: none once a URL is due for renewal.
    pub fn held(
        &mut self,
        endpoint: &str,
        epoch: &str,
        blob: &str,
        now: i64,
    ) -> Option<StreamGrant> {
        self.scoped(endpoint, epoch);
        self.grants
            .get(blob)
            .filter(|grant| !matches!(grant, StreamGrant::Url { .. }) || fresh(grant, now))
            .cloned()
    }

    /// What to do for a URL to stream a blob from; `renew` asks again
    /// regardless, as after a refused URL. A removed copy never comes back.
    pub fn need(&mut self, endpoint: &str, epoch: &str, blob: &str, renew: bool, now: i64) -> Need {
        self.scoped(endpoint, epoch);
        match self.grants.get(blob) {
            Some(grant @ StreamGrant::Gone { .. }) => Need::Have(grant.clone()),
            Some(grant) if !renew && fresh(grant, now) => Need::Have(grant.clone()),
            _ => Need::Ask {
                scope: self.scope.clone(),
            },
        }
    }

    /// Vendetta answered an ask made in `scope`: kept, unless refused or
    /// granted by a server since replaced.
    pub fn settle(&mut self, scope: &str, blob: &str, grant: &StreamGrant) {
        if scope != self.scope {
            return;
        }
        match grant {
            StreamGrant::Refused { .. } => {
                self.grants.remove(blob);
            }
            _ => {
                self.grants.insert(blob.to_owned(), grant.clone());
            }
        }
    }

    /// Forgets a URL the server no longer honours (a 404), so the next ask is fresh.
    pub fn drop_url(&mut self, blob: &str) {
        if matches!(self.grants.get(blob), Some(StreamGrant::Url { .. })) {
            self.grants.remove(blob);
        }
    }

    /// The blobs whose copy this server, in this lifetime, said was removed.
    pub fn gone(&mut self, endpoint: &str, epoch: &str) -> Vec<String> {
        self.scoped(endpoint, epoch);
        let mut gone: Vec<String> = self
            .grants
            .iter()
            .filter(|(_, grant)| matches!(grant, StreamGrant::Gone { .. }))
            .map(|(blob, _)| blob.clone())
            .collect();
        gone.sort_unstable();
        gone
    }

    /// Unpaired: nothing granted before is kept.
    pub fn clear(&mut self) {
        self.grants.clear();
        self.scope.clear();
    }
}

/// What the server's answer to a media URL says to do after a player failed on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum StreamFailure {
    Renew,
    Gone,
    Unplayable,
    Retry,
}

/// A player's failure, read with the URL's status: 401, 403 and 404 an
/// expired or unknown URL (ask again), 410 a removed copy; a URL that serves
/// while the player still refuses it is a format it can't play.
pub fn stream_failure(status: Option<u16>, decode_error: bool) -> StreamFailure {
    match status {
        Some(401 | 403 | 404) => StreamFailure::Renew,
        Some(410) => StreamFailure::Gone,
        Some(200..=299) if decode_error => StreamFailure::Unplayable,
        _ => StreamFailure::Retry,
    }
}

// MARK: Kept copies

/// At most this much is kept: 1 GiB.
pub const KEPT_CAP: i64 = 1 << 30;

/// The copies to drop so the rest fit under `cap`, each (id, bytes, last
/// used): the least recently used first, never one in `keep` (just kept, or
/// being played).
pub fn evictions(copies: &[(String, i64, i64)], cap: i64, keep: &[String]) -> Vec<String> {
    let mut total: i64 = copies.iter().map(|copy| copy.1).sum();
    let mut order: Vec<&(String, i64, i64)> = copies.iter().collect();
    order.sort_by(|a, b| (a.2, &a.0).cmp(&(b.2, &b.0)));
    let mut dropped = Vec::new();
    for (id, bytes, _) in order {
        if total <= cap {
            break;
        }
        if keep.contains(id) {
            continue;
        }
        dropped.push(id.clone());
        total -= bytes;
    }
    dropped
}

/// A download is kept only when it is as long as the blob says.
pub fn whole(bytes: i64, size: i64) -> bool {
    size > 0 && bytes == size
}

/// What to do with an answer to a request for the bytes from `offset` on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ffi", derive(uniffi::Enum))]
pub enum RangeAnswer {
    /// The bytes asked for: add them to what is there.
    Append,
    /// The whole file from its start: what is there goes.
    Restart,
    Refused,
}

/// Reads a download's answer: 206 from exactly `offset`, or 200 with the
/// whole file. Anything else, a range starting elsewhere included, is refused.
pub fn range_answer(status: u16, content_range: Option<&str>, offset: i64) -> RangeAnswer {
    match status {
        200 => RangeAnswer::Restart,
        206 => {
            let start = content_range
                .map(str::trim)
                .filter(|range| range.len() > 6 && range[..6].eq_ignore_ascii_case("bytes "))
                .and_then(|range| {
                    let digits: String = range[6..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    digits.parse::<i64>().ok()
                });
            if start == Some(offset) {
                RangeAnswer::Append
            } else {
                RangeAnswer::Refused
            }
        }
        _ => RangeAnswer::Refused,
    }
}

/// Failed tries in a row, none adding a byte, after which a download stops;
/// what it has stays for the next play to go on from.
pub const DOWNLOAD_TRIES: u32 = 4;

/// Seconds to wait before the next try after `failures` in a row.
pub fn backoff(failures: u32) -> f64 {
    let doubled = 1u64 << failures.saturating_sub(1).min(8);
    (doubled as f64).min(8.0)
}

/// Frames a second when the blob doesn't say.
pub const FALLBACK_FPS: f64 = 30.0;

/// A blob's frame rate when it gives a usable one, else 30.
pub fn frames_per_second(rate: Option<f64>) -> f64 {
    rate.filter(|rate| rate.is_finite() && *rate > 0.0 && *rate <= 240.0)
        .unwrap_or(FALLBACK_FPS)
}
