// Streamed media: what `media` answers, and what a device keeps of a video or audio file.
import * as kit from "./rust";

/** A `media_result` frame, as `docs/app-protocol.md` describes it; typeshare does not generate it. */
export interface MediaResult {
  type: "media_result";
  request: string;
  ok: boolean;
  /** A path on the endpoint's origin, for this device and blob only. */
  url?: string;
  /** When the URL stops working, in Unix milliseconds: an hour away. */
  expires_ms?: number;
  /** Only with `ok: false`: the copy was kept once and removed since, and never comes back. */
  gone?: boolean;
  message?: string;
}

/** What `media` granted: a URL to stream from, or why not. */
export type MediaGrant =
  | { kind: "url"; url: string; expires: number }
  /** Removed from Vendetta's store: it never comes back. */
  | { kind: "gone"; message: string }
  | { kind: "refused"; message: string };

/** What a blob that is no longer kept reads, wherever it shows. */
export const NO_LONGER_KEPT = "No longer kept";

/** A grant is asked for again this long before it expires. */
export const MEDIA_MARGIN_MS = 5 * 60_000;

/**
 * A path on the endpoint's origin: `wss://` as `https://`, `ws://` as
 * `http://`. An absolute http(s) URL stays as it is.
 */
export function resolveMediaUrl(path: string, endpoint: string | undefined): string | undefined {
  return kit.mediaResolve(path, endpoint);
}

/** A `media_result`'s grant, its URL resolved against the endpoint; one without `expires_ms` lasts an hour. */
export function parseMediaResult(frame: unknown, endpoint: string | undefined, now = Date.now()): MediaGrant | undefined {
  if (!frame || typeof frame !== "object") return undefined;
  const typed = (frame as { type?: unknown }).type === undefined ? { ...frame, type: "media_result" } : frame;
  const json = kit.mediaParseResult(JSON.stringify({ request: "", ...typed }), endpoint, now);
  return json === undefined ? undefined : (JSON.parse(json) as MediaGrant);
}

/** Whether a grant can still be handed out: more than the margin left. */
export function grantFresh(grant: MediaGrant | undefined, now = Date.now()): boolean {
  return grant?.kind === "url" && grant.expires - now > MEDIA_MARGIN_MS;
}

/**
 * When to ask for the next URL: the margin before it expires, never sooner
 * than a minute, so a clock ahead of the server's never asks again at once, forever.
 */
export function refreshDelay(expires: number, now = Date.now()): number {
  return kit.mediaRefreshDelay(expires, now);
}

/** What the server's answer to a media URL says to do after a player failed on it. */
export type StreamFailure = "renew" | "gone" | "unplayable" | "retry";

/**
 * A player's failure, read with the URL's status: `404` is an expired or
 * unknown URL (ask again), `410` a removed copy; a URL that serves while the
 * player still refuses it is a format the browser can't play.
 */
export function streamFailure(status: number | undefined, decodeError: boolean): StreamFailure {
  return kit.mediaStreamFailure(status, decodeError) as StreamFailure;
}

// MARK: Kept copies

export interface KeptCopy {
  id: string;
  bytes: number;
  /** When a player last used it, in Unix milliseconds. */
  used: number;
}

/** At most this much is kept: 1 GiB. */
export const KEPT_CAP = 1 << 30;

/**
 * The copies to drop so the rest fit under `cap`: the least recently used
 * first, never one in `keep` (just kept, or being played).
 */
export function evictions(copies: KeptCopy[], cap = KEPT_CAP, keep: Set<string> = new Set()): string[] {
  return kit.mediaEvictions(copies.map((c) => c.id), Float64Array.from(copies, (c) => c.bytes), Float64Array.from(copies, (c) => c.used), cap, [...keep]);
}

/** A download is kept only when it is as long as the blob says. */
export function wholeCopy(bytes: number, size: number): boolean {
  return size > 0 && bytes === size;
}

// MARK: Frames

/** A blob's frame rate when it gives a usable one, else 30. */
export function framesPerSecond(rate: number | undefined): number {
  return kit.mediaFramesPerSecond(rate);
}

/** The frame showing at `seconds`. */
export function frameIndex(seconds: number, fps: number): number {
  return kit.videoFrameIndex(seconds, fps);
}

/**
 * The time of the frame `frames` away from the one showing at `seconds`:
 * halfway through it, so a seek lands on that frame and no neighbour, within
 * the first and last frames once a length is known.
 */
export function frameStep(seconds: number, frames: number, fps: number, duration?: number, durationMs?: number): number {
  const at = kit.videoFrameMiddle(Math.max(0, frameIndex(seconds, fps) + frames), fps);
  const known = (duration !== undefined && Number.isFinite(duration) && duration > 0) || durationMs !== undefined;
  return known ? kit.videoFrameClamp(at, Number.isFinite(duration) ? (duration ?? 0) : 0, durationMs, fps) : at;
}

/** A place in a video as the viewer reads it: `m:ss.t`, tenths of a second. */
export function timeLabel(ms: number): string {
  return kit.markTime(ms);
}

/** The viewer's speeds, slowest first. */
export const SPEEDS = [0.25, 0.5, 1, 1.5, 2];

export function speedLabel(rate: number): string {
  return `${rate}×`;
}

/** A video or audio file's length as its tiles show it: `m:ss`, or `h:mm:ss` past an hour. */
export function duration(ms: number): string {
  return kit.markDuration(ms);
}

/** What a chat shows as a picture: a photo or a video. */
export function isVideo(blob: { mime: string }): boolean {
  return blob.mime.startsWith("video/");
}

export function isVisual(blob: { mime: string }): boolean {
  return blob.mime.startsWith("image/") || isVideo(blob);
}

/** Listed with `size: 0`: the copy was removed, and clients show it unavailable. */
export function isGone(blob: { size: number }): boolean {
  return kit.blobIsGone(blob.size);
}
