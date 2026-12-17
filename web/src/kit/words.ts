// The kit's words for spans of time, logins, subagents and file sizes (crates/kit/src/words.rs),
// each asked once: rows read them as they draw, and a span's words fill here as the clock ticks.
import type * as Wire from "./wire";
import * as kit from "./rust";

/** One stretch of a span and its words, `{w}` `{d}` `{h}` `{m}` `{s}` filled with whole units. */
interface SpanShape {
  from_ms: number;
  until_ms: number | null;
  template: string;
}

interface SpanShapes {
  ago: SpanShape[];
  deletes_in: SpanShape[];
  stale_for: SpanShape[];
  elapsed: SpanShape[];
}

let shapes: SpanShapes | undefined;

function spanShapes(): SpanShapes {
  return (shapes ??= JSON.parse(kit.wordsSpanShapes()) as SpanShapes);
}

const UNITS: readonly (readonly [string, number])[] = [
  ["{w}", 604_800_000],
  ["{d}", 86_400_000],
  ["{h}", 3_600_000],
  ["{m}", 60_000],
  ["{s}", 1000],
];

/** `span` in the words of the stretch it falls in, as `words::fill`. */
export function fill(stretches: readonly SpanShape[], span: number): string {
  const shape = stretches.find((s) => span >= s.from_ms && (s.until_ms === null || span < s.until_ms));
  if (!shape) return "";
  let rest = Math.max(0, span);
  let text = shape.template;
  for (const [key, unit] of UNITS) {
    if (!text.includes(key)) continue;
    const whole = Math.floor(rest / unit);
    rest -= whole * unit;
    text = text.replaceAll(key, String(whole));
  }
  return text;
}

/** How long ago, briefly: "now", "5m", "3h", "2d", "1w"; nothing when the time is unknown. */
export function ago(at: number, now = Date.now()): string {
  return at > 0 ? fill(spanShapes().ago, now - at) : "";
}

function remembered<K>(ask: (key: K) => string): (key: K) => string {
  const known = new Map<K, string>();
  return (key) => {
    let words = known.get(key);
    if (words === undefined) {
      if (known.size >= 1024) known.clear();
      words = ask(key);
      known.set(key, words);
    }
    return words;
  };
}

/** How a login provider reads: "Claude", "Codex", "Google", "Its own". */
export const loginName: (provider: Wire.LoginProvider) => string = remembered((provider) => kit.wordsLoginName(provider));
/** Where a login comes from: "Coordinator", "This worker". */
export const loginSource: (source: Wire.LoginSource) => string = remembered((source) => kit.wordsLoginSource(source));
/** A subagent's status: "Starting", "Waiting", "Running". */
export const subagentStatus: (status: Wire.SubagentStatus) => string = remembered((status) => kit.wordsSubagentStatus(status));
/** A file's size, 1000-based: "512 bytes", "2 KB", "3.4 MB". */
export const fileSize: (bytes: number) => string = remembered((bytes) => kit.wordsFileSize(bytes));
