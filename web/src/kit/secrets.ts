// A secret request's card (docs/app-protocol.md, "Secret requests") in the kit's words
// (`secret_card`): which agent asks for what, how long a yes lasts, how the request ended,
// and how long it stays open. Never a value: the request holds none. Agents' and password
// managers' text follows one text rule for secret cards (`secretIsolated`, `secretPlain`).
import { knownHarnesses } from "./harnesses";
import * as kit from "./rust";
import type * as Wire from "./wire";

export interface SecretCardWords {
  agent: string;
  verb: string;
  what: string;
  provider: string;
  requester: string;
  items: { title: string; words: string }[];
  save: string | null;
  vaults: { id: string; name: string }[];
  decided_vault: string | null;
  origin: string | null;
  ask_label: string | null;
  words_label: string | null;
  reason: string | null;
  command: string | null;
  changes: { title: string; detail: string }[];
  always_title: string;
  always_message: string;
  outcome: string | null;
}

/** What the card says. */
export function secretWords(card: Wire.SecretCard): SecretCardWords {
  return JSON.parse(kit.secretCardWords(JSON.stringify(card), knownHarnesses()) ?? "null") as SecretCardWords;
}

/** Text set in its own direction, without format characters. */
export const isolated = (text: string) => kit.secretIsolated(text);

/** How long an open card waits for the owner. */
export const timeLeft = (expiresMs: number, now = Date.now()) => kit.secretTimeLeft(expiresMs, now);
