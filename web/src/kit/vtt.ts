// A video's subtitle tracks and the WebVTT subset Vendetta serves them as.
import * as kit from "./rust";
import type * as Wire from "./wire";

/** One timed line of a track, numbered by its place in the file from 1. */
export interface Cue {
  number: number;
  startMs: number;
  endMs: number;
  text: string;
}

/** A video's tracks still kept, with cues to show, each once: a track is named by its content. */
export function tracks(video: { subtitles?: Wire.Subtitle[] } | undefined): Wire.Subtitle[] {
  const seen = new Set<string>();
  return (video?.subtitles ?? []).filter((track) => track.cues > 0 && !seen.has(track.id) && !!seen.add(track.id));
}

/** Its name in a switch: the label, with the language when there is one ("Narration · BG"). */
export function trackTitle(track: Wire.Subtitle): string {
  return kit.subtitleTrackTitle(track.label, track.language ?? undefined);
}

/**
 * The normalized WebVTT Vendetta serves a track as: `WEBVTT`, a blank line,
 * then per cue its number, `hh:mm:ss.mmm --> hh:mm:ss.mmm`, and its text with
 * `&`, `<`, `>` escaped. Read leniently: ids, settings and other blocks are
 * skipped, and cues are numbered by their place. Not WebVTT is undefined.
 */
export function parseVtt(text: string): Cue[] | undefined {
  const cues = kit.subtitleParse(text);
  return cues === undefined ? undefined : (JSON.parse(cues) as Cue[]);
}

/** A stretch of a video over which the same caption shows. */
export interface CaptionSpan {
  startMs: number;
  endMs: number;
  /** The cues showing, by number. */
  numbers: number[];
  text: string;
}

/** What a track shows over the whole video, worked out once when it loads. */
export function captionSpans(cues: Cue[]): CaptionSpan[] {
  return JSON.parse(kit.subtitleCaptionSpans(JSON.stringify(cues))) as CaptionSpan[];
}

/** The last cue starting at or before `ms`: what an added cue at the play head follows (0 for none). */
export function before(cues: Cue[], ms: number): number {
  return kit.subtitleBefore(JSON.stringify(cues), ms);
}

/** The stretch showing at `ms`, if a caption shows. */
export function captionAt(spans: CaptionSpan[] | undefined, ms: number): CaptionSpan | undefined {
  return spans?.find((span) => span.startMs <= ms && ms < span.endMs);
}

/** What shows at `ms`, or nothing. */
export function captionText(spans: CaptionSpan[] | undefined, ms: number): string | undefined {
  return captionAt(spans, ms)?.text;
}
