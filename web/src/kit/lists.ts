// The chat list in sections, Snooze's choices and a row's right column, as the kit decides them
// (crates/kit/src/list_state.rs, snooze.rs, chat_row.rs). The apps draw what these return and never sort.
import type { AgentState } from "./models";
import * as kit from "./rust";
import type * as Wire from "./wire";

export type SectionKind = "needs_you" | "review" | "working" | "snoozed" | "settled" | "project";

/** What the sections read of a chat this device holds. */
export interface StateChat {
  topic: string;
  state?: AgentState;
  /** Its final reply or another message waits unread. */
  unread?: boolean;
  /** Since when a question or approval waits, else since its last activity. */
  sinceMs?: number;
  snoozedUntilMs?: number;
  settled?: boolean;
  /** Its project's group, which names its project in By state. */
  group?: string;
  /** Muted: By state leaves it out unless an approval waits. */
  muted?: boolean;
}

export interface SectionRow {
  topic: string;
  depth: number;
  band: Wire.ListBand;
  managedBy?: string;
  elsewhere?: boolean;
  /** Its project's group; none for a chat in no project. */
  project?: string;
  /** Its project's name: By state writes it in faint text at the start of the row's second line. */
  projectName?: string;
}

export interface Section {
  /** The project's ID (By project), else the kind's name. */
  id: string;
  kind: SectionKind;
  title: string;
  /** Shown folded, with `count`, until opened: Snoozed and Settled. */
  folded: boolean;
  /** The chats it holds; `rows.length`. */
  count: number;
  /** By project: its most urgent state, what a collapsed project's header draws. */
  mark?: AgentState;
  rows: SectionRow[];
}

export interface Sections {
  /** The Master's chat, above every section. */
  master?: string;
  sections: Section[];
}

/** The list by state (Needs you, Review, Working, folded Snoozed and Settled) or by project (the tree, Needs you first). `list` is the server's, after `listView`. */
export function listSections(view: "state" | "project", list: Wire.ChatList, chats: StateChat[], nowMs: number): Sections {
  const text = kit.listSections(JSON.stringify({ view, list, chats, nowMs }));
  return text ? (JSON.parse(text) as Sections) : { sections: [] };
}

export interface SnoozeChoice {
  id: "hour" | "tonight" | "tomorrow" | "custom";
  title: string;
  /** When it comes back; none for `custom`, which the app asks for. */
  untilMs: number | null;
}

/** What Snooze offers at `nowMs` to an owner `offsetMin` minutes east of UTC. */
export function snoozeChoices(nowMs: number, offsetMin: number): SnoozeChoice[] {
  return JSON.parse(kit.snoozeChoices(JSON.stringify({ nowMs, offsetMin }))) as SnoozeChoice[];
}

/** A row's right column: how long it waited, then its changes or pull request. */
export interface RowRight {
  /** "now", "5m", "2h", "3d". */
  waited: string | null;
  /** `+14 −2`, or `#412` when it has a pull request. */
  git: string | null;
  /** The pull request's state, for its colour: merged and closed are quiet. */
  pull: Wire.PullState | null;
}

export function rowRight(sinceMs: number | undefined, nowMs: number, git: Wire.TopicGit | undefined): RowRight {
  const text = kit.rowRight(JSON.stringify({ sinceMs, nowMs, git }));
  return text ? (JSON.parse(text) as RowRight) : { waited: null, git: null, pull: null };
}
