// The owner's marks on an agent's photos, videos, and audio files: drafts,
// their numbering across one reply, the pictures that show them, and every
// check Vendetta makes before it takes them (crates/chat-router/src/marks.rs).
import type { Blob, Message } from "./models";
import { isGone } from "./media";
import * as kit from "./rust";
import type { Cue } from "./vtt";
import type * as Wire from "./wire";

// MARK: Places and times

/** A rectangle on a picture, 0 to 1 of it from its top left. */
export interface MarkRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** A highlighter stroke: `width` is a fraction of the picture's width. */
export interface MarkStroke {
  width: number;
  points: [number, number][];
}

/** Where on a picture a mark is. */
export type MarkRegion = { rect: MarkRect } | { stroke: MarkStroke };

/** When in a video or sound a mark is: one frame, or a segment. */
export type MarkTime = { at: number } | { start: number; end: number };

/** On a subtitle cue: which, and what the owner suggests. */
export interface CueMark {
  track: string;
  cue: number;
  edit?: Wire.CueEdit;
  suggest?: string;
}

/** A recording kept in this browser until its send is accepted. */
export interface VoiceClip {
  /** The local blob that holds it. */
  id: string;
  mime: string;
  size: number;
  /** Seconds. */
  duration?: number;
}

/** The owner's note on a place in a photo, video, or audio file, as the editor holds it. */
export interface DraftMark {
  /** The editor's own handle; never sent. */
  id: string;
  number: number;
  blob: string;
  note: string;
  time?: MarkTime;
  region?: MarkRegion;
  /** Order of creation, which breaks ties in numbering. */
  seq: number;
  /** The note spoken, recorded in this browser; never in what `send` takes for the mark. */
  voice?: VoiceClip;
  cue?: CueMark;
}

const [maxMarks, maxPictures, maxNote] = kit.markDraftLimits();
export const MAX_MARKS = maxMarks;
export const MAX_NOTE = maxNote;
export const MAX_PICTURES = maxPictures;
/** The marked pictures' long side. */
export const PICTURE_PIXELS = 2048;
/** A drawn highlight's width. */
export const STROKE_WIDTH = 0.035;

export const isImage = (blob: Pick<Blob, "mime">) => blob.mime.startsWith("image/");
export const isVideo = (blob: Pick<Blob, "mime">) => blob.mime.startsWith("video/");
/** An agent's audio file Vendetta keeps, not a voice note or spoken reply. */
export const isAudioFile = (blob: Pick<Blob, "mime" | "id">) => blob.mime.startsWith("audio/") && blob.id.startsWith("m-");
/** What marks can go on: a photo, a video, or an audio file. */
export const isMarkable = (blob: Pick<Blob, "mime" | "id">) => kit.blobIsMarkable(blob.mime, blob.id);

/** A note's length as Vendetta counts it: Unicode scalars, not characters. */
export function noteLength(note: string): number {
  return kit.markNoteLength(note);
}

/** A note cut to what Vendetta takes, by scalars. */
export function fitted(note: string): string {
  return kit.markFitted(note);
}

/** As Vendetta refuses them: control characters (category Cc) but newline. Joiners and other format characters are fine. */
export function hasControl(note: string): boolean {
  return kit.markHasControl(note);
}

/** Kept inside the picture and at least `minimum` a side. */
export function clampRect(rect: MarkRect, minimum = 0.01): MarkRect {
  return rectOf(kit.markRectClamped(flatRect(rect), minimum));
}

const flatRect = (rect: MarkRect) => new Float64Array([rect.x, rect.y, rect.w, rect.h]);
const rectOf = ([x, y, w, h]: Float64Array): MarkRect => ({ x, y, w, h });
const flatPoints = (points: [number, number][]) => new Float64Array(points.flat());
function pointsOf(flat: Float64Array): [number, number][] {
  const points: [number, number][] = [];
  for (let i = 0; i + 1 < flat.length; i += 2) points.push([flat[i], flat[i + 1]]);
  return points;
}

export function rectValid(rect: MarkRect): boolean {
  return kit.markRectValid(flatRect(rect));
}

export function strokeValid(stroke: MarkStroke): boolean {
  return stroke.points.every((p) => p.length === 2) && kit.markStrokeValid(stroke.width, flatPoints(stroke.points));
}

export function regionValid(region: MarkRegion): boolean {
  return "rect" in region ? rectValid(region.rect) : strokeValid(region.stroke);
}

/** A stroke's points' bounds, widened by half its width (in the picture's height units through `aspect`, width over height), within the picture. */
export function strokeBounds(stroke: MarkStroke, aspect = 1): MarkRect {
  return rectOf(kit.markStrokeBounds(stroke.width, flatPoints(stroke.points), aspect));
}

export function regionBounds(region: MarkRegion, aspect = 1): MarkRect {
  return "rect" in region ? region.rect : strokeBounds(region.stroke, aspect);
}

/** The frame a region on a time is drawn on. */
export function frameMs(time: MarkTime): number {
  return "at" in time ? time.at : time.start;
}

// MARK: Strokes

/** As sent: points inside the picture, at most 64 of them, the width within bounds. */
export function simplified(stroke: MarkStroke, aspect = 1): MarkStroke {
  return { width: kit.markStrokeWidth(stroke.width), points: pointsOf(kit.markStrokePoints(flatPoints(stroke.points), aspect)) };
}

// MARK: Reading

/** `0:03.2`, `1:02:03.5`: tenths are enough to read. */
export function markTime(ms: number): string {
  return kit.markTime(ms);
}

/** `0:42`: a length. */
export function markDuration(ms: number): string {
  return kit.markDuration(ms);
}

/** How a mark reads in a list: its time, if any, and kind. */
export function markSummary(mark: Pick<DraftMark, "time" | "region">): string {
  const time = mark.time;
  const region = mark.region ? ("rect" in mark.region ? "rect" : "stroke") : undefined;
  return time && "at" in time ? kit.markSummary(time.at, undefined, undefined, region) : kit.markSummary(undefined, time?.start, time?.end, region);
}

// MARK: The wire

/** As `send` takes it: never the editor's handle or the recording. */
export function wireMark(mark: DraftMark): Wire.Mark {
  const wire: Wire.Mark = { number: mark.number, blob: mark.blob, note: mark.note };
  if (mark.time && "at" in mark.time) wire.at_ms = mark.time.at;
  else if (mark.time) {
    wire.start_ms = mark.time.start;
    wire.end_ms = mark.time.end;
  }
  if (mark.region && "rect" in mark.region) wire.rect = { ...mark.region.rect };
  else if (mark.region) wire.stroke = { width: mark.region.stroke.width, points: mark.region.stroke.points.map(([x, y]) => [x, y]) };
  if (mark.cue) {
    wire.track = mark.cue.track;
    wire.cue = mark.cue.cue;
    if (mark.cue.edit) wire.cue_edit = mark.cue.edit;
    if (mark.cue.suggest !== undefined) wire.suggest = mark.cue.suggest;
  }
  return wire;
}

/** A sent mark, as a message carries it. */
export function fromWireMark(wire: Wire.Mark): DraftMark {
  const time: MarkTime | undefined =
    wire.at_ms !== undefined ? { at: wire.at_ms } : wire.start_ms !== undefined && wire.end_ms !== undefined ? { start: wire.start_ms, end: wire.end_ms } : undefined;
  const region: MarkRegion | undefined = wire.rect
    ? { rect: { ...wire.rect } }
    : wire.stroke
      ? { stroke: { width: wire.stroke.width, points: wire.stroke.points.filter((p) => p.length === 2).map(([x, y]) => [x, y] as [number, number]) } }
      : undefined;
  const cue: CueMark | undefined =
    wire.track !== undefined && wire.cue !== undefined ? { track: wire.track, cue: wire.cue, ...(wire.cue_edit ? { edit: wire.cue_edit } : {}), ...(wire.suggest !== undefined ? { suggest: wire.suggest } : {}) } : undefined;
  return {
    id: `mark-${wire.number}`,
    number: wire.number,
    blob: wire.blob,
    note: wire.note ?? "",
    seq: wire.number,
    ...(time ? { time } : {}),
    ...(region ? { region } : {}),
    ...(cue ? { cue } : {}),
  };
}

/** A blob as the wire has it, for the kit's checks. */
export function wireBlob(blob: Blob): Wire.BlobRef {
  return { id: blob.id, mime: blob.mime, size: blob.size, width: blob.width, height: blob.height, file_name: blob.fileName, duration_ms: blob.durationMs, subtitles: blob.subtitles };
}

/** Marks as the kit's draft takes them: the wire's fields, the handle, when made, and whether spoken. */
const kitMarks = (marks: DraftMark[]) => JSON.stringify(marks.map((m) => ({ ...wireMark(m), id: m.id, seq: m.seq, spoken: !!m.voice })));

// MARK: Drafts

/** The owner's unsent marks on one reply's media, kept when the editor closes. */
export interface MarkDraft {
  /** The reply's first message (see `markGroups`): the draft's key. */
  group: string;
  topic?: string;
  /** The reply's photos, videos, and audio files, in the order shown. */
  blobs: string[];
  /** The audio files among `blobs`: their marks are times, never on a picture. */
  audio: string[];
  marks: DraftMark[];
  text: string;
  /** The reply spoken instead of written. */
  replyVoice?: VoiceClip;
  nextSeq: number;
}

export function newDraft(group: string, topic: string | undefined, blobs: string[], audio: string[] = []): MarkDraft {
  return { group, topic, blobs, audio, marks: [], text: "", nextSeq: 1 };
}

/** Marks already numbered, as a sent message carries them. */
export function numberedDraft(marks: DraftMark[], audio: string[] = []): MarkDraft {
  const sorted = marks.slice().sort((a, b) => a.number - b.number);
  return { group: "", blobs: [], audio, marks: sorted, text: "", nextSeq: Math.max(0, ...sorted.map((m) => m.seq)) + 1 };
}

export function isEmptyDraft(draft: MarkDraft): boolean {
  return !draft.marks.length && !draft.text && !draft.replyVoice;
}

/**
 * Numbered across the reply: by media in the order shown, then time, then
 * creation; a video's cue marks after its other marks, as made.
 */
export function renumber(draft: MarkDraft): MarkDraft {
  const byId = new Map(draft.marks.map((m) => [m.id, m]));
  const order = JSON.parse(kit.markDraftOrder(JSON.stringify(draft.blobs), kitMarks(draft.marks))) as string[];
  const sorted = order.length === draft.marks.length ? order.map((id) => byId.get(id)!) : draft.marks;
  return { ...draft, marks: sorted.map((m, index) => (m.number === index + 1 ? m : { ...m, number: index + 1 })) };
}

let handles = 0;
/** A fresh handle for a mark being made. */
export function markId(): string {
  handles += 1;
  return `m${Date.now().toString(36)}-${handles}`;
}

/** Adds a mark; returns the draft and the mark, numbered. */
export function addMark(draft: MarkDraft, mark: Omit<DraftMark, "id" | "number" | "seq"> & { id?: string }): [MarkDraft, DraftMark] {
  const made: DraftMark = { ...mark, note: mark.note ?? "", id: mark.id ?? markId(), number: 0, seq: draft.nextSeq };
  const next = renumber({ ...draft, nextSeq: draft.nextSeq + 1, marks: [...draft.marks, made] });
  return [next, next.marks.find((m) => m.id === made.id)!];
}

/** Changes a mark, keeping its place in the order it was made. */
export function updateMark(draft: MarkDraft, mark: DraftMark): MarkDraft {
  const index = draft.marks.findIndex((m) => m.id === mark.id);
  if (index < 0) return draft;
  const marks = draft.marks.slice();
  marks[index] = { ...mark, seq: marks[index].seq };
  return renumber({ ...draft, marks });
}

export function removeMark(draft: MarkDraft, id: string): MarkDraft {
  return renumber({ ...draft, marks: draft.marks.filter((m) => m.id !== id) });
}

export function findMark(draft: MarkDraft, id: string | undefined): DraftMark | undefined {
  return id === undefined ? undefined : draft.marks.find((m) => m.id === id);
}

export function marksOn(draft: MarkDraft, blob: string): DraftMark[] {
  return draft.marks.filter((m) => m.blob === blob);
}

/** The change, remove, or note mark on one cue, if any. */
export function cueMark(draft: MarkDraft, video: string, track: string, cue: number): DraftMark | undefined {
  return draft.marks.find((m) => m.blob === video && m.cue?.track === track && m.cue?.cue === cue && m.cue?.edit !== "add");
}

/**
 * Sets what the owner did to a cue. Editing a mark (`editing`) replaces it,
 * keeping its spoken note; undefined clears it. A change, remove, or note
 * replaces the cue's own mark, one per cue; an add is a mark of its own.
 */
export function setCue(draft: MarkDraft, mark: Omit<DraftMark, "id" | "number" | "seq"> | undefined, editing?: string): [MarkDraft, DraftMark | undefined] {
  const existing =
    findMark(draft, editing) ?? (mark?.cue && mark.cue.edit !== "add" ? cueMark(draft, mark.blob, mark.cue.track, mark.cue.cue) : undefined);
  if (!mark) return [existing ? removeMark(draft, existing.id) : draft, undefined];
  if (!existing) return addMark(draft, mark);
  const next = updateMark(draft, { ...mark, id: existing.id, number: existing.number, seq: existing.seq, voice: mark.voice ?? existing.voice });
  return [next, findMark(next, existing.id)];
}

/** Every recording the draft holds: the marks' notes, then the reply. */
export function draftClips(draft: MarkDraft): VoiceClip[] {
  return [...draft.marks.flatMap((m) => (m.voice ? [m.voice] : [])), ...(draft.replyVoice ? [draft.replyVoice] : [])];
}

/** The seconds a new recording may take, the send's clips sharing `maxSeconds`; `replacing` is the clip whose time is free again. */
export function voiceSecondsLeft(draft: MarkDraft, maxSeconds: number, replacing?: VoiceClip): number {
  const used = draftClips(draft)
    .filter((c) => c.id !== replacing?.id)
    .reduce((sum, c) => sum + (c.duration ?? 0), 0);
  return Math.max(0, maxSeconds - used);
}

/** Why its recordings can't go together, else undefined. */
export function voiceProblem(draft: MarkDraft, maxSeconds: number): string | undefined {
  const clips = draftClips(draft);
  return kit.markVoiceProblem(new Float64Array(clips.map((c) => c.duration ?? 0)), new Float64Array(clips.map((c) => c.size)), maxSeconds);
}

/** One picture sent with marks: a photo, or one video frame, and the numbers it shows. */
export interface MarkPicture {
  blob: string;
  /** The frame, for a video. */
  timeMs?: number;
  numbers: number[];
}

/**
 * The pictures to send: one per photo with marks, and one per video frame
 * with a region or a frame mark. A segment without a region joins its first
 * frame's picture when there is one. Cue and audio marks have none.
 */
export function markPictures(draft: Pick<MarkDraft, "marks" | "audio">): MarkPicture[] {
  return JSON.parse(kit.markDraftPictures(JSON.stringify(draft.marks.map(wireMark)), JSON.stringify(draft.audio))) as MarkPicture[];
}

/**
 * Why the marks can't be sent as they are, else undefined. `media` are the
 * reply's blobs, `cues` the loaded cues of their tracks (`cueTable`). A video
 * or sound Vendetta gave no length takes any time.
 */
export function draftProblem(draft: MarkDraft, media: Blob[], cues: Record<string, Cue[]> = {}): string | undefined {
  return kit.markDraftProblem(kitMarks(draft.marks), JSON.stringify(media.map(wireBlob)), JSON.stringify(cues));
}

// MARK: Sends kept until accepted

/** A marked send as it went, kept in this browser with its pictures and recordings until the agent accepts it. */
export interface MarkSend {
  /** The draft it came from, dropped once accepted. */
  draft?: string;
  topic?: string;
  replyTo: string;
  text: string;
  /** As sent, each with its recording, if spoken. */
  marks: DraftMark[];
  marked: Wire.BlobRef[];
  replyVoice?: VoiceClip;
  /** The pictures' local blobs, each with the numbers it shows. */
  pictures: { id: string; mime: string; numbers: number[] }[];
}

/** The recordings, each with the mark it speaks for, the reply's last. */
export function sendVoices(send: Pick<MarkSend, "marks" | "replyVoice">): { clip: VoiceClip; mark?: number }[] {
  return [...send.marks.flatMap((m) => (m.voice ? [{ clip: m.voice, mark: m.number }] : [])), ...(send.replyVoice ? [{ clip: send.replyVoice }] : [])];
}

/** The words sent: none when the reply is spoken. */
export function sentText(send: Pick<MarkSend, "text" | "replyVoice">): string {
  return send.replyVoice ? "" : send.text.trim();
}

// MARK: Frames

/** Where frames can be marked: an exact frame at the very end usually can't be read, so times stop one frame before it. */
export const VideoFrames = {
  last: (duration: number, durationMs: number | undefined, fps: number): number => kit.videoFrameLast(duration, durationMs, fps),
  /** Halfway through frame `index`, clear of rounding at its edges. */
  middle: (index: number, fps: number): number => kit.videoFrameMiddle(index, fps),
  /** The frame showing at `seconds`. */
  index: (seconds: number, fps: number): number => kit.videoFrameIndex(seconds, fps),
  clamp: (time: number, duration: number, durationMs: number | undefined, fps: number): number => kit.videoFrameClamp(time, duration, durationMs, fps),
  /** Where a video paused while playing stands: the frame showing, within the frames that can be marked. */
  paused: (seconds: number, duration: number, durationMs: number | undefined, fps: number): number => kit.videoFramePaused(seconds, duration, durationMs, fps),
  /** Where Play starts: where the owner stands, or from the start once on the last frame. */
  playStart: (time: number, duration: number, durationMs: number | undefined, fps: number): number => kit.videoFramePlayStart(time, duration, durationMs, fps),
};

// MARK: One reply's media

/**
 * Each message's group, by message ID: the first message of its reply, which
 * the photos, videos, and audio files after it join.
 */
export function markGroups(messages: readonly Message[]): Map<string, string> {
  const input = messages.map((m) => ({ id: m.id, from: m.from, history: !!m.history, kind: m.kind, text: m.text, markable: m.blobs.some(isMarkable) }));
  const groups = JSON.parse(kit.markGroups(JSON.stringify(input))) as string[];
  return new Map(messages.map((m, index) => [m.id, groups[index] ?? m.id]));
}

/** A photo, video, or audio file in a chat, with the message it came in and its reply's group. */
export interface MediaItem {
  blob: Blob;
  message: string;
  topic?: string;
  group: string;
}

/** Every photo, video, and audio file of `messages`, oldest first, each once. */
export function mediaItems(messages: readonly Message[]): MediaItem[] {
  const groups = markGroups(messages);
  const seen = new Set<string>();
  const items: MediaItem[] = [];
  for (const message of messages) {
    const group = groups.get(message.id) ?? message.id;
    for (const blob of message.blobs) {
      if (!isMarkable(blob) || seen.has(blob.id)) continue;
      seen.add(blob.id);
      items.push({ blob, message: message.id, topic: message.topic, group });
    }
  }
  return items;
}

/** Whether an item's message is one Vendetta has: an owner's message still sending can't be marked. */
export function canMark(item: MediaItem): boolean {
  return !!item.message && !item.message.startsWith("local-") && !isGone(item.blob);
}
