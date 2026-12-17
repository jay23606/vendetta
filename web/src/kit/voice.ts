// Voice notes: how long one may be, what to say as it nears that, and the
// owner's notes this browser keeps until Vendetta accepts them, as the kit
// decides them (crates/kit/src/voice/notes.rs).
import * as kit from "./rust";

/** A usable limit in seconds: a whole number of at least one, else the default. */
export function voiceLimit(value: unknown): number {
  return kit.voiceLimit(typeof value === "number" ? value : undefined);
}

/** Whole seconds left before the limit while a minute or less remains; otherwise none. */
export function timeLeft(elapsed: number, limit: number): number | undefined {
  return kit.voiceTimeLeft(elapsed, limit);
}

/** The recorder's time left, as it shows it: "0:42 left". */
export function leftLabel(seconds: number): string {
  return kit.voiceLeftLabel(seconds);
}

/** An owner's voice note kept on this device until Vendetta accepts it or the owner discards it. */
export interface KeptVoice {
  /** The send's client ID. */
  clientId: string;
  /** Its message, once Vendetta has it. */
  message?: string;
  /** Its attachments' blob IDs: `local-…` until the server names them. */
  blobs: string[];
  /** Its chat; none for the root chat. */
  topic?: string;
  /** When it was recorded, in ms. */
  at: number;
}

/** The kept notes within the bounds (the newest 20, a week at most), in the order given, and those to forget. `kept` comes in the order kept. */
export function boundKept(kept: readonly KeptVoice[], now: number): { kept: KeptVoice[]; dropped: KeptVoice[] } {
  const gone = new Set(kit.keptVoiceExpired(JSON.stringify(kept.map((note) => ({ id: note.clientId, at_ms: note.at }))), now));
  return { kept: kept.filter((note) => !gone.has(note.clientId)), dropped: kept.filter((note) => gone.has(note.clientId)) };
}
