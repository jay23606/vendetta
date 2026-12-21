//! Reply media/file/subtitle attachment, remote file fetching, reply images, and delivery fingerprints.

use super::{Agent, Destination, Format, Message, Router};
use crate::{Attached, Rendered};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use vendetta_media::Image;

pub(super) struct ReplyContext<'a> {
    pub(super) anchor: &'a str,
    pub(super) message_id: &'a str,
    pub(super) cursor: Option<&'a str>,
}

struct RemoteFile<'a> {
    kind: vendetta_media::video::Linked,
    path: &'a Path,
    max_bytes: u64,
    remote_remaining: u64,
}

impl Router {
    /// Maximum remote file bytes fetched for one reply across workers (50 MiB).
    const MAX_REMOTE_REPLY_BYTES: u64 = 50 * 1024 * 1024;

    /// The videos, audio files, and documents a final reply links, kept by
    /// the transport, in link order; each one that stays a link adds a line
    /// saying why to the reply's parts. Only the reply's first audio sounds.
    pub(super) fn reply_media(
        &mut self,
        destination: &Destination,
        agent: &Agent,
        text: &str,
        context: ReplyContext<'_>,
        parts: &mut Vec<Rendered>,
    ) -> Result<Vec<Attached>> {
        let ReplyContext {
            anchor,
            message_id,
            cursor,
        } = context;
        use vendetta_media::video::{Linked, MAX_AUDIO, MAX_VIDEOS, Refusal};
        let capabilities = self.transport.capabilities();
        if !capabilities.takes_media && !capabilities.takes_files {
            return Ok(Vec::new());
        }
        let mut attached = Vec::new();
        let mut notes = Vec::new();
        let mut seen = HashSet::new();
        let mut references: Vec<(Linked, bool, PathBuf, String)> =
            vendetta_media::video::media_references(text)
                .into_iter()
                .filter_map(|reference| {
                    let (kind, path) =
                        vendetta_media::video::media_reference_path(&reference.target)?;
                    // A chat service takes a reply's documents, never its videos.
                    let wanted = if kind == Linked::File {
                        capabilities.takes_files
                    } else {
                        capabilities.takes_media
                    };
                    if !wanted {
                        return None;
                    }
                    let (resolved, path) = if path.is_absolute() {
                        (true, vendetta_media::video::normalize_path(&path))
                    } else if agent.cwd.is_absolute() {
                        (
                            true,
                            vendetta_media::video::normalize_path(&agent.cwd.join(path)),
                        )
                    } else {
                        (false, vendetta_media::video::normalize_path(&path))
                    };
                    if !seen.insert((kind, resolved, path.clone())) {
                        return None;
                    }
                    Some((kind, resolved, path, reference.label))
                })
                .collect();
        let count = |kind: Linked, references: &[(Linked, bool, PathBuf, String)]| {
            references
                .iter()
                .filter(|(found, ..)| *found == kind)
                .count()
        };
        if count(Linked::Video, &references) > MAX_VIDEOS {
            notes.push("This reply links more than ten videos; none were attached.".to_owned());
            references.retain(|(kind, ..)| *kind != Linked::Video);
        }
        if count(Linked::Audio, &references) > MAX_AUDIO {
            notes.push(
                "This reply links more than twenty audio files; none were attached.".to_owned(),
            );
            references.retain(|(kind, ..)| *kind != Linked::Audio);
        }
        if count(Linked::Subtitles, &references) > vendetta_media::subtitles::MAX_LINKS {
            notes.push(
                "This reply links more than sixteen subtitle files; none were attached.".to_owned(),
            );
            references.retain(|(kind, ..)| *kind != Linked::Subtitles);
        }
        if count(Linked::File, &references) > vendetta_media::file::MAX_FILES {
            notes.push("This reply links more than ten files; none were attached.".to_owned());
            references.retain(|(kind, ..)| *kind != Linked::File);
        }
        let names = {
            let paths: Vec<&Path> = references
                .iter()
                .map(|(_, _, path, _)| path.as_path())
                .collect();
            distinct_names(&paths)
        };
        let remote = self.files_unreachable(agent);
        let mut remote_remaining = Self::MAX_REMOTE_REPLY_BYTES;
        let mut sounded = false;
        // Each linked video, resolved, with its place among `attached` once kept.
        let mut videos: Vec<(PathBuf, Option<usize>)> = Vec::new();
        let mut subtitles: Vec<(PathBuf, String, String)> = Vec::new();
        for ((kind, resolved, path, label), name) in references.into_iter().zip(names) {
            let noun = kind.noun();
            let verb = if kind == Linked::Subtitles {
                "were"
            } else {
                "was"
            };
            if agent.sandbox.is_some() {
                notes.push(format!(
                    "{noun} {name} {verb} not attached: {} stay in the project sandbox.",
                    match kind {
                        Linked::Video => "videos",
                        Linked::Audio => "audio files",
                        Linked::Subtitles => "subtitles",
                        Linked::File => "files",
                    }
                ));
                continue;
            }
            if !resolved {
                notes.push(format!(
                    "{noun} {name} {verb} not attached: {}.",
                    Refusal::Unreadable
                ));
                continue;
            }
            if kind == Linked::Subtitles {
                subtitles.push((path, name, label));
                continue;
            }
            let pinned = if !remote {
                self.effect()?.pin_media(destination, anchor, kind, &path)
            } else if let Some(decided) = self.effect()?.media_decision(destination, anchor, &path)
            {
                decided
            } else {
                let max_bytes = match kind {
                    Linked::File => self
                        .effect()?
                        .max_file_bytes()
                        .unwrap_or(vendetta_media::file::MAX_FILE_BYTES),
                    _ => vendetta_media::video::MAX_VIDEO_BYTES,
                };
                match self.fetch_agent_file(
                    agent,
                    ReplyContext {
                        anchor,
                        message_id,
                        cursor,
                    },
                    RemoteFile {
                        kind,
                        path: &path,
                        max_bytes,
                        remote_remaining,
                    },
                ) {
                    Ok(Ok((staged, bytes))) => {
                        remote_remaining = remote_remaining.saturating_sub(bytes);
                        self.effect()?
                            .pin_staged_media(destination, anchor, kind, &path, staged)
                    }
                    Ok(Err(refusal)) => {
                        self.effect()?
                            .record_media_refusal(destination, anchor, &path, refusal);
                        Err(refusal)
                    }
                    Err(_) => {
                        self.effect()?.record_media_refusal(
                            destination,
                            anchor,
                            &path,
                            Refusal::Unreadable,
                        );
                        Err(Refusal::Unreadable)
                    }
                }
            };
            if kind == Linked::Video {
                let place = pinned
                    .as_ref()
                    .ok()
                    .filter(|blob| blob.mime.starts_with("video/"))
                    .map(|_| attached.len());
                videos.push((path.clone(), place));
            }
            match pinned {
                Ok(blob) => {
                    let audio = blob.mime.starts_with("audio/");
                    let notify = !(audio && sounded);
                    sounded |= audio;
                    attached.push(Attached {
                        blob,
                        label,
                        notify,
                    });
                }
                Err(Refusal::Converting) => notes.push(format!(
                    "{noun} {name} is being converted to play here; it follows."
                )),
                Err(refusal) => notes.push(format!("{noun} {name} was not attached: {refusal}.")),
            }
        }
        // Tracks go with the videos kept, and are listed on their blobs.
        if !subtitles.is_empty() || videos.iter().any(|(_, place)| place.is_some()) {
            if !remote {
                let plain: Vec<(PathBuf, String)> = subtitles
                    .into_iter()
                    .map(|(path, _, label)| (path, label))
                    .collect();
                notes.extend(self.effect()?.attach_tracks(
                    destination,
                    anchor,
                    &videos,
                    &mut attached,
                    &plain,
                ));
            } else {
                let mut staged_tracks = Vec::new();
                for (path, name, label) in subtitles {
                    if self
                        .effect()?
                        .track_decided(destination, anchor, &videos, &path)
                    {
                        staged_tracks.push((path, label, None));
                        continue;
                    }
                    match self.fetch_agent_file(
                        agent,
                        ReplyContext {
                            anchor,
                            message_id,
                            cursor,
                        },
                        RemoteFile {
                            kind: Linked::Subtitles,
                            path: &path,
                            max_bytes: vendetta_media::subtitles::MAX_BYTES as u64,
                            remote_remaining,
                        },
                    ) {
                        Ok(Ok((staged, bytes))) => {
                            remote_remaining = remote_remaining.saturating_sub(bytes);
                            staged_tracks.push((path, label, Some(staged)));
                        }
                        Ok(Err(refusal)) => {
                            let why = match refusal {
                                Refusal::TooLarge | Refusal::TooLargeHere => {
                                    vendetta_media::subtitles::Refusal::TooLarge.to_string()
                                }
                                other => other.to_string(),
                            };
                            notes.push(format!("Subtitles {name} were not attached: {why}."));
                        }
                        Err(_) => {
                            notes.push(format!(
                                "Subtitles {name} were not attached: {}.",
                                Refusal::Unreadable
                            ));
                        }
                    }
                }
                notes.extend(self.effect()?.attach_staged_tracks(
                    destination,
                    anchor,
                    &videos,
                    &mut attached,
                    &staged_tracks,
                ));
            }
        }
        if !notes.is_empty() {
            parts.extend(self.transport.render(&notes.join("\n"), Format::Plain)?);
        }
        Ok(attached)
    }

    /// Reads a linked file from `agent`'s worker in pieces into a private
    /// temporary file; returns `Ok(Ok((file, size)))` on success, `Ok(Err(refusal))`
    /// when refused by media/size bounds, and `Err` on transport/control failures.
    fn fetch_agent_file(
        &mut self,
        agent: &Agent,
        context: ReplyContext<'_>,
        file: RemoteFile<'_>,
    ) -> Result<std::result::Result<(tempfile::TempPath, u64), vendetta_media::video::Refusal>>
    {
        let ReplyContext {
            anchor,
            message_id,
            cursor,
        } = context;
        let RemoteFile {
            kind,
            path,
            max_bytes,
            remote_remaining,
        } = file;
        use serde_json::json;
        use std::io::{Seek, SeekFrom, Write};
        use vendetta_media::video::{Linked, Refusal};
        let mut offset = 0u64;
        let mut stamp: Option<String> = None;
        let mut expected_size: Option<u64> = None;
        let mut temp = tempfile::NamedTempFile::new()?;
        let effective_max = max_bytes.min(remote_remaining);
        loop {
            let reply = self.read_within(
                "read_agent_file",
                json!({
                    "id": agent.id,
                    "anchor": anchor,
                    "message_id": message_id,
                    "cursor": cursor,
                    "path": path.to_string_lossy(),
                    "offset": offset,
                    "max_bytes": effective_max,
                    "stamp": stamp,
                }),
                Duration::from_secs(45),
            )?;
            let chunk: vendetta_protocol::rpc::people::AgentFile =
                serde_json::from_value(reply).context("Invalid read_agent_file response")?;
            if let Some(code) = chunk.refusal.as_deref() {
                let refusal = match Refusal::from_code(code).unwrap_or(Refusal::Unreadable) {
                    Refusal::TooLarge | Refusal::TooLargeHere => {
                        if chunk.size <= max_bytes && chunk.size > remote_remaining {
                            Refusal::RemoteTooLarge
                        } else if kind == Linked::File {
                            if chunk.size > vendetta_media::file::MAX_FILE_BYTES {
                                Refusal::FileTooLarge
                            } else {
                                Refusal::TooLargeHere
                            }
                        } else if chunk.size > vendetta_media::video::MAX_VIDEO_BYTES {
                            Refusal::TooLarge
                        } else {
                            Refusal::TooLargeHere
                        }
                    }
                    other => other,
                };
                return Ok(Err(refusal));
            }
            if chunk.size == 0 || chunk.size > effective_max || chunk.offset != offset {
                return Ok(Err(Refusal::Unreadable));
            }
            if let Some(size) = expected_size
                && size != chunk.size
            {
                return Ok(Err(Refusal::Unreadable));
            }
            expected_size = Some(chunk.size);
            if stamp.is_none() {
                stamp = chunk.stamp.clone();
            } else if chunk.stamp != stamp {
                return Ok(Err(Refusal::Unreadable));
            }
            let bytes = STANDARD
                .decode(&chunk.data)
                .context("Invalid read_agent_file base64")?;
            if bytes.is_empty() || offset + bytes.len() as u64 > chunk.size {
                return Ok(Err(Refusal::Unreadable));
            }
            temp.write_all(&bytes)?;
            offset += bytes.len() as u64;
            if offset == chunk.size {
                temp.as_file().sync_all()?;
                temp.as_file_mut().seek(SeekFrom::Start(0))?;
                return Ok(Ok((temp.into_temp_path(), chunk.size)));
            }
        }
    }
}

/// Shortest unique trailing path suffix for each path when two or more distinct
/// paths share the same file name.
pub(super) fn distinct_names(paths: &[&Path]) -> Vec<String> {
    let bases: Vec<String> = paths
        .iter()
        .map(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string())
        })
        .collect();
    let components: Vec<Vec<&std::ffi::OsStr>> = paths
        .iter()
        .map(|path| path.components().map(|c| c.as_os_str()).collect())
        .collect();
    let suffix = |parts: &[&std::ffi::OsStr], count: usize| -> PathBuf {
        let start = parts.len().saturating_sub(count);
        parts[start..].iter().collect()
    };
    (0..paths.len())
        .map(|index| {
            let collisions: Vec<usize> = (0..paths.len())
                .filter(|&other| other != index && bases[other] == bases[index])
                .collect();
            if collisions.is_empty() {
                return bases[index].clone();
            }
            let own = &components[index];
            for count in 2..=own.len() {
                let candidate = suffix(own, count);
                if collisions
                    .iter()
                    .all(|&other| suffix(&components[other], count) != candidate)
                {
                    return candidate.to_string_lossy().into_owned();
                }
            }
            paths[index].display().to_string()
        })
        .collect()
}

/// A reply's images; `remote` when this router's disk is not its agent's
/// worker's, whose worker loaded them (`load_images`).
pub(super) fn reply_images(
    message: &Message,
    agent: &Agent,
    remote: bool,
    local_root: Option<&Path>,
) -> Result<Vec<Image>> {
    ensure!(message.images.len() <= 10, "Too many native images");
    // A sandbox, or another machine's worker, loads its agent's images
    // itself: the image files, artifact root, and working directory of its
    // response name nothing here, and are never opened, whatever it sends.
    let elsewhere = agent.sandbox.is_some() || remote;
    ensure!(
        !elsewhere || message.image_refs.is_empty(),
        "A reply from another machine named image files"
    );
    ensure!(
        message.images_error.is_none(),
        "The agent's worker could not load the reply's images"
    );
    let cwd = &agent.cwd;
    let mut images = Vec::new();
    for image in &message.images {
        ensure!(
            image.data.len() <= vendetta_media::MAX_IMAGE_BYTES.div_ceil(3) * 4,
            "Native image exceeds bounds"
        );
        let decoded = Image::from_bytes(STANDARD.decode(&image.data)?)?;
        ensure!(
            decoded.mime() == image.mime_type,
            "Native image MIME does not match its bytes"
        );
        images.push(decoded);
    }
    if elsewhere {
        return Ok(images);
    }
    let linked = crate::replies::load(&message.image_refs, cwd, local_root)?;
    ensure!(images.len() + linked.len() <= 10, "Too many reply images");
    images.extend(linked);
    Ok(images)
}

pub(super) fn fingerprint(parts: &[Rendered], images: &[Image]) -> Result<String> {
    // A delivery checksum detects content/chunking changes without persisting text.
    let mut hash = 0xcbf29ce484222325_u64;
    for part in parts {
        for byte in serde_json::to_vec(&part.payload)? {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        hash = (hash ^ 0xff).wrapping_mul(0x100000001b3);
    }
    if !images.is_empty() {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(hash.to_le_bytes());
        for image in images {
            digest.update((image.bytes().len() as u64).to_le_bytes());
            digest.update(image.bytes());
        }
        return Ok(format!("{:x}", digest.finalize()));
    }
    Ok(format!("{hash:016x}"))
}
