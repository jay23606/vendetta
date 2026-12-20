// What a chat's row shows and a manager's team strip says, as the kit decides them (crates/kit/src/chat_row.rs).
import type { AgentState } from "./models";
import * as kit from "./rust";

/** What a row is drawn from. */
export interface RowFacts {
  state?: AgentState;
  away?: boolean;
  sandbox_down?: boolean;
  unlinked?: boolean;
  muted?: boolean;
  kept?: boolean;
  unread?: number;
  starting?: boolean;
  failed?: string;
  busy?: { deleting?: boolean; stopping?: boolean; force_stopping?: boolean; restarting?: boolean; interrupting?: boolean; renaming?: boolean; muting?: boolean; keeping?: boolean; team_updating?: boolean };
  /** Drawn in a chat's header: a force stop and an interrupt show; a row reads a force stop as stopping. */
  header?: boolean;
}

export type Tone = "live" | "ready" | "ask" | "alarm" | "limit" | "quiet";

export interface RowLook {
  /** The state its mark draws: unknown while its worker is out of reach. */
  state: AgentState;
  tone: Tone;
  ring: boolean;
  dimmed: boolean;
  /** The dot before the title. */
  unread: boolean;
  /** The count at the end, from two. */
  count: string | null;
  mark: { kind: "start" } | { kind: "failed"; label: string } | { kind: "busy"; label: string } | null;
  spoken: string;
}

/** Kept by their facts: rows redraw often with few combinations. */
const looks = new Map<string, RowLook>();

export function rowLook(facts: RowFacts): RowLook {
  const key = JSON.stringify(facts);
  let look = looks.get(key);
  if (!look) {
    if (looks.size >= 1024) looks.clear();
    look = JSON.parse(kit.rowLook(key)) as RowLook;
    looks.set(key, look);
  }
  return look;
}

/** The kit's words for marks drawn apart from a chat's row, as a history entry's or a chat header's. */
export interface BusyWords {
  deleting: string;
  stopping: string;
  forceStopping: string;
  restarting: string;
  interrupting: string;
  renaming: string;
  /** Muting it, or unmuting, as its mute is on its way. */
  muting(muted: boolean): string;
  /** Keeping it, or no longer, as its keep is on its way. */
  keeping(kept: boolean): string;
}

let words: BusyWords | undefined;

/** Asked of the kit once. */
export function busyWords(): BusyWords {
  if (words) return words;
  const label = (busy: RowFacts["busy"], held: Pick<RowFacts, "muted" | "kept"> = {}) => {
    const mark = rowLook({ state: "idle", header: true, ...held, busy }).mark;
    return mark?.kind === "busy" ? mark.label : "";
  };
  const [muting, unmuting] = [label({ muting: true }), label({ muting: true }, { muted: true })];
  const [keeping, unkeeping] = [label({ keeping: true }), label({ keeping: true }, { kept: true })];
  words = {
    deleting: label({ deleting: true }),
    stopping: label({ stopping: true }),
    forceStopping: label({ force_stopping: true }),
    restarting: label({ restarting: true }),
    interrupting: label({ interrupting: true }),
    renaming: label({ renaming: true }),
    muting: (muted) => (muted ? unmuting : muting),
    keeping: (kept) => (kept ? unkeeping : keeping),
  };
  return words;
}

export interface TeamWords {
  /** "3 members", folded "3 members hidden, 1 needs you". */
  summary: string;
  /** "Expand team" while folded, else "Collapse team". */
  action: string;
  /** Folded, its members by state in the counts' order. */
  counts: [AgentState, number][];
  waiting: number;
  /** Its members by state, read aloud: "2 running, 1 starting". */
  spoken: string;
}

/** Kept by their input, as rows' looks are: strips redraw often with few combinations. */
const teams = new Map<string, TeamWords>();

/** A manager's team strip: `members` each once, at any depth. */
export function teamWords(members: readonly AgentState[], folded: boolean): TeamWords {
  const key = `${members.join(",")}|${folded}`;
  let words = teams.get(key);
  if (!words) {
    if (teams.size >= 1024) teams.clear();
    words = JSON.parse(kit.teamFold([...members], folded)) as TeamWords;
    teams.set(key, words);
  }
  return words;
}

/** The order states are counted in: what needs the owner first, exited last. */
export const COUNTED_ORDER = kit.countedStates() as AgentState[];
