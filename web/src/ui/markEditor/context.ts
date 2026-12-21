// Shared context, parts registry, and draft/blob helpers for MarkEditor.
import { type ComponentType, createContext, type RefObject, useContext } from "react";
import * as chat from "../../kit/chatState";
import { type MarkDraft, type MediaItem, canMark, isAudioFile, mediaItems, newDraft } from "../../kit/marks";
import { framesPerSecond } from "../../kit/media";
import type { Blob } from "../../kit/models";
import type * as Wire from "../../kit/wire";
import { store } from "../../model/store";

export const NO_VOICE = "Voice notes need transcription in Vendetta. Type the note instead.";

/** What the editor shares with parts others add to it, such as a video's cues. */
export interface MarkEditorState {
  item: MediaItem;
  draft: MarkDraft;
  /** Saves the draft, renumbered. */
  update(draft: MarkDraft): void;
  selected?: string;
  select(id: string | undefined): void;
  /** The editor's own player for the video or sound shown, once it has loaded. */
  media: RefObject<HTMLVideoElement | null>;
  /** Where the owner stands, in seconds, and as the milliseconds a mark takes. */
  time: number;
  timeMs: number;
  playing: boolean;
  /** Goes to a time and shows its exact frame. */
  seek(seconds: number): void;
  /** Runs `action` once the editor stands on the exact frame shown, pausing first if it plays. */
  onFrame(action: () => void): void;
  /** Pauses where it stands, for what moves the time itself. */
  stop(): void;
}

export const MarkEditorContext = createContext<MarkEditorState | undefined>(undefined);
export const useMarkEditor = () => useContext(MarkEditorContext);

/** Parts others add: over the stage (captions), and the panel beside the marks list (a video's cues). */
export const editorParts: { stage?: ComponentType; panel?: ComponentType; tools?: ComponentType } = {};

/** Opens the editor on the reply a chat's photo, video, or audio file came in. */
export function openMarks(topic: string | undefined, blob: string, time?: number) {
  store.marks.open({ topic, blob, time });
}

/** The reply an item came in, in the chat as it is now: what one marks session holds. */
export function markableItems(topic: string | undefined, blob: string): MediaItem[] | undefined {
  const items = mediaItems(store.state.messages[chat.key(topic)] ?? []);
  const item = items.find((i) => i.blob.id === blob);
  if (!item || !canMark(item)) return undefined;
  return items.filter((i) => i.group === item.group && canMark(i));
}

/** A saved draft brought up to the media shown now: their order, and which are sounds. */
export function restored(saved: MarkDraft | undefined, items: MediaItem[]): MarkDraft {
  const group = items[0].group;
  const blobs = items.map((i) => i.blob.id);
  const audio = items.filter((i) => isAudioFile(i.blob)).map((i) => i.blob.id);
  return saved ? { ...saved, blobs, audio } : newDraft(group, items[0].topic, blobs, audio);
}

export function frameRate(blob: Blob): number {
  return framesPerSecond(blob.frameRate);
}

/** As the server lists a blob. */
export function wireBlob(blob: Blob): Wire.BlobRef {
  return {
    id: blob.id,
    mime: blob.mime,
    size: blob.size,
    ...(blob.width !== undefined ? { width: blob.width } : {}),
    ...(blob.height !== undefined ? { height: blob.height } : {}),
    ...(blob.fileName !== undefined ? { file_name: blob.fileName } : {}),
    ...(blob.durationMs !== undefined ? { duration_ms: blob.durationMs } : {}),
    ...(blob.frameRate !== undefined ? { frame_rate: blob.frameRate } : {}),
  };
}
