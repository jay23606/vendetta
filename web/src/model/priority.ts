// Command mode's priority cards: every open question and approval the command
// feed covers and what is said of each, as the kit gives them
// (crates/kit/src/command.rs).
import * as chat from "../kit/chatState";
import type { Choice } from "../kit/models";

export interface PriorityCard {
  kind: "question" | "approval";
  /** The agent's chat. */
  topic: string;
  /** The message holding the question's or the dialog's buttons. */
  message: string;
  ts: number;
  /** The agent's title. */
  title: string;
  /** What it asks: "Wants to run a command" over an approval's `code`, the call's title without. */
  text: string;
  /** The same with the agent's name before it. */
  headline: string;
  tool?: string;
  /** The command or other argument, one line. */
  code?: string;
  /** An approval's Allow once and Deny buttons; a question's options when one press answers it. */
  allow?: Choice;
  deny?: Choice;
  options: Choice[];
  /** What is said when it arrives. */
  announcement: string;
}

const memo = new WeakMap<chat.ChatState, { json: string; cards: PriorityCard[] }>();

function cardsOf(state: chat.ChatState): { json: string; cards: PriorityCard[] } {
  const known = memo.get(state);
  if (known) return known;
  const json = chat.priorityCardsJson(state);
  const out = { json, cards: JSON.parse(json) as PriorityCard[] };
  memo.set(state, out);
  return out;
}

/** Every open question and approval the feed covers, newest first: one question per agent, its newest. */
export function priorityCards(state: chat.ChatState): PriorityCard[] {
  return cardsOf(state).cards;
}

/** The same, as the kit's line takes them. */
export function priorityCardsJson(state: chat.ChatState): string {
  return cardsOf(state).json;
}

/** The cards of every agent, a team's members too: what the owner can answer where it shows. */
export function openCards(state: chat.ChatState): PriorityCard[] {
  return JSON.parse(chat.openCardsJson(state)) as PriorityCard[];
}
