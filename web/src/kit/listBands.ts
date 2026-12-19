// The By state list's bands: what needs the owner, what is ready to review, what works, then the folded
// ones. Worked out here from each chat's state until the kit's lifecycle list (`chat_list.rs`) gives them.
import * as chat from "./chatState";
import { type Topic, needsAttention } from "./models";

export type Band = "needs" | "review" | "working" | "snoozed" | "settled";

export const BAND_TITLES: Record<Band, string> = {
  needs: "Needs you",
  review: "Review",
  working: "Working",
  snoozed: "Snoozed",
  settled: "Settled",
};

/** The bands that show folded, with their count, until opened. */
export const FOLDED_BANDS: readonly Band[] = ["snoozed", "settled"];

/** The band a chat belongs to: asks come first, a ready chat is for review, an ended one is settled. */
export function bandOf(topic: Topic): Band {
  if (needsAttention(topic.state)) return "needs";
  if (topic.state === "exited") return "settled";
  if (topic.state === "idle") return "review";
  return "working";
}

export interface BandRows {
  band: Band;
  topics: Topic[];
}

/**
 * Every chat once, in its band: longest wait first where the owner is needed, the newest activity
 * first in the others. The Master is not in a band; the list pins it first.
 */
export function bands(state: chat.ChatState, topics: readonly Topic[]): BandRows[] {
  const seen = new Set<string>();
  const out = new Map<Band, Topic[]>();
  for (const topic of topics) {
    if (topic.master || seen.has(topic.id)) continue;
    seen.add(topic.id);
    const band = bandOf(topic);
    out.set(band, [...(out.get(band) ?? []), topic]);
  }
  const at = (topic: Topic) => chat.activity(state, topic);
  return (Object.keys(BAND_TITLES) as Band[]).flatMap((band) => {
    const list = out.get(band);
    if (!list?.length) return [];
    return [{ band, topics: [...list].sort((a, b) => (band === "needs" ? at(a) - at(b) : at(b) - at(a))) }];
  });
}
