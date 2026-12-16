// Command mode: an open line to the Master. What its replies' agent lines are
// and what of a reply is read aloud (both the kit's, crates/kit/src/command.rs),
// and the device's `command` state.
import type { Message } from "../kit/models";
import * as kit from "../kit/rust";

/** The conversation a paragraph or list item names when its whole content is one link to it, with no reply anchor. */
export function agentLine(text: string): string | undefined {
  return kit.commandAgentLine(text);
}

/** An agent line's own link text, when it is `[text](vendetta://conversation/…)`. */
export function agentLineLabel(text: string): string | undefined {
  return kit.commandAgentLineLabel(text);
}

/** The agent lines of a reply's Markdown, as written: each paragraph or list item that is one. */
export function agentLines(markdown: string): string[] {
  return (JSON.parse(kit.commandAgentLines(markdown)) as { text: string }[]).map((line) => line.text);
}

/** What of a reply is read aloud: its speakable text without its agent lines, which show as rows. */
export function withoutAgentLines(markdown: string, spoken: string): string {
  return kit.commandWithoutAgentLines(markdown, spoken);
}

/** A message's Markdown: its text, or a running turn's responses. */
export function markdownOf(message: Message): string {
  return message.responses?.length ? message.responses.join("\n\n") : message.text;
}

/** The `command` request this device sends: on, and the agent open beside the Master. */
export function commandFrame(on: boolean, lookingAt?: string): Record<string, unknown> {
  return on && lookingAt ? { type: "command", on, looking_at: lookingAt } : { type: "command", on };
}

/** Two tones a fifth apart, short and soft: something arrived that the owner did not ask for. */
export async function earcon(): Promise<void> {
  if (typeof AudioContext === "undefined") return;
  const context = new AudioContext();
  try {
    if (context.state === "suspended") await context.resume().catch(() => {});
    const gain = context.createGain();
    gain.connect(context.destination);
    const at = context.currentTime;
    gain.gain.setValueAtTime(0.0001, at);
    gain.gain.exponentialRampToValueAtTime(0.12, at + 0.02);
    gain.gain.exponentialRampToValueAtTime(0.0001, at + 0.32);
    for (const [frequency, start] of [
      [660, 0],
      [990, 0.12],
    ] as const) {
      const tone = context.createOscillator();
      tone.frequency.value = frequency;
      tone.connect(gain);
      tone.start(at + start);
      tone.stop(at + start + 0.2);
    }
    await new Promise((resolve) => setTimeout(resolve, 380));
  } finally {
    void context.close().catch(() => {});
  }
}
