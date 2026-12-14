// An agent's row in the chat lists, with its team's rails, and a starting agent's row.
import { Check } from "lucide-react";
import { memo, useMemo, useState } from "react";
import * as chat from "../kit/chatState";
import { type AgentState, type Topic, sandboxDown, simpleSandbox, topicPlace, unreachableWorker, simpleState } from "../kit/models";
import { COUNTED_STATES } from "../kit/projects";
import { type TeamFold, count } from "../kit/teams";
import { store, useApp } from "../model/store";
import { type Confirmation, GlyphCounts, RowHost, Spinner, type StateCount, UnreadBadge, cx, ChatMark, UnreadDot, colored, colorStyle, useManagerColor } from "./common";
import { useSwipeActions } from "./touch";
import { useChatActions } from "./chatActions";
import { StartIcon } from "./Start";

export function highlight(text: string, query: string) {
  const q = query.trim();
  if (q.length < 2) return text;
  const at = text.toLowerCase().indexOf(q.toLowerCase());
  if (at < 0) return text;
  return (
    <>
      {text.slice(0, at)}
      <mark>{text.slice(at, at + q.length)}</mark>
      {text.slice(at + q.length)}
    </>
  );
}

/** What a manager's row shows of its team: as primitives, so rows stay memoized. */
export interface TeamProps {
  /** Members listed beneath the manager; only a manager with some can fold them. */
  team?: number;
  /** Comma-separated states of all members in the team, in display order. */
  states?: string;
  /** Its members are hidden beneath it. */
  folded?: boolean;
  /** How many hidden members need the owner. */
  attention?: number;
  /** Folding is off while a search shows every match. */
  foldable?: boolean;
}

/** The chats a drag may move `list[at]` among, itself included: its siblings in its group (docs/protocol.md, List order). */
export function siblingsOf(list: readonly chat.TreeRow[], at: number): string[] | undefined {
  return at < 0 ? undefined : chat.siblings(list, at).map((i) => list[i].topic.id);
}

/** A manager row's team props from its fold; none for other rows. */
export function teamProps(fold: TeamFold | undefined, foldable: boolean): TeamProps {
  return fold ? { team: fold.members, states: fold.states.join(","), folded: fold.folded, attention: fold.attention, foldable } : {};
}

/**
 * A team's rails, in its managers' colours: on a member, one for each manager it is listed
 * beneath, down the gutter its fold sits in; on an open manager, the start of its own.
 */
function TeamRails({ topic, chain, open, depth }: { topic: string; chain: string; open: boolean; depth: number }) {
  return (
    <>
      {chain
        .split("\n")
        .filter(Boolean)
        .map((manager, level) => (
          <TeamRail key={manager} manager={manager} level={level} />
        ))}
      {open && <TeamRail manager={topic} level={depth} start />}
    </>
  );
}

function TeamRail({ manager, level = 0, start = false }: { manager: string; level?: number; start?: boolean }) {
  const color = useManagerColor(manager);
  return <span className={cx("team-rail", start && "is-start", ...colored(color))} style={{ ...colorStyle(color), "--level": level } as React.CSSProperties} aria-hidden />;
}

/** Group a team's member states into per-state counts, ordered like project header counts. */
function teamStateCounts(states: readonly AgentState[]): StateCount[] {
  const byState = new Map<AgentState, number>();
  for (const state of states) byState.set(state, (byState.get(state) ?? 0) + 1);
  return [...COUNTED_STATES, "exited" as const]
    .filter((state) => byState.has(state))
    .map((state) => ({ state, count: byState.get(state)! }));
}

/**
 * A manager's thin strip directly beneath its title area: quiet neutral while expanded, with
 * per-state counts at the end of the strip while collapsed. Clicking toggles the team.
 */
function TeamStrip({ topic, title, team, states = "", folded, attention, foldable }: { topic: string; title: string; team: number; states?: string; folded: boolean; attention: number; foldable: boolean }) {
  const members = states ? (states.split(",") as AgentState[]) : [];
  const counts = teamStateCounts(members);
  const summary = folded ? `${count(team, "member")} hidden${attention ? `, ${attention} need${attention === 1 ? "s" : ""} you` : ""}` : `Hide ${count(team, "member")}`;
  return (
    <button
      type="button"
      className={cx("team-strip", folded && "is-collapsed")}
      aria-expanded={!folded}
      aria-label={folded ? `Show ${title}’s team` : `Hide ${title}’s team`}
      title={foldable ? summary : "A search shows every match"}
      disabled={!foldable}
      onClick={() => store.toggleTeam(topic)}
    >
      <span className="team-strip__track" aria-hidden />
      {folded && counts.length > 0 && <GlyphCounts counts={counts} label={summary} />}
    </button>
  );
}

/** Where a drop on a row puts the dragged one: before it on its top half, after it on its bottom. */
type DropSide = "before" | "after";

function dropSide(event: React.DragEvent<HTMLElement>): DropSide {
  const box = event.currentTarget.getBoundingClientRect();
  return event.clientY < box.top + box.height / 2 ? "before" : "after";
}

/** The order `siblings` take once `dragged` lands beside `target`; none when it would not move. */
export function droppedOrder(siblings: readonly string[], dragged: string, target: string, side: DropSide): string[] | undefined {
  if (dragged === target || !siblings.includes(dragged) || !siblings.includes(target)) return undefined;
  const next = siblings.filter((id) => id !== dragged);
  next.splice(next.indexOf(target) + (side === "after" ? 1 : 0), 0, dragged);
  return next.every((id, i) => id === siblings[i]) ? undefined : next;
}

export const TopicRow = memo(function TopicRow({
  topic: given,
  title,
  selected,
  onConfirm,
  query,
  depth = 0,
  onPick,
  team,
  states,
  folded = false,
  attention = 0,
  foldable = true,
  onOpen,
  above = "",
  siblings,
}: TeamProps & {
  /** Sibling topic IDs at this level (project top-level or inside a team), enabling drag reorder. */
  siblings?: string[];
  /** The managers it is listed beneath, outermost first, one per line: the last is this row's. */
  above?: string;
  /** What a tap does instead of opening the chat. */
  onOpen?: () => void;
  topic: Topic;
  title: string;
  selected: boolean;
  onConfirm: (c: Confirmation) => void;
  query: string;
  /** How many managers above it it is listed beneath: 0 at the top level. */
  depth?: number;
  /** Chooses the row while the list selects agents; without it, the row is never chosen. */
  onPick?: (topic: string, event: React.MouseEvent) => void;
}) {
  // Simple never tells a ready agent from one that is not running.
  const simpleMode = useApp((s) => s.simple);
  const topic = useMemo(() => (simpleMode ? { ...given, state: simpleState(given.state), sandbox: simpleSandbox(given.sandbox) } : given), [simpleMode, given]);
  // Another worker's, out of reach: its last state is no longer known, and it is read-only.
  const awayOn = useApp((s) => unreachableWorker(topic, s.endpoints));
  const away = !!awayOn;
  const place = useMemo(() => (away ? undefined : topicPlace(topic)), [away, topic]);
  const historyProvider = useApp((s) => (!topic.provider ? s.history?.find((e) => e.topic === topic.id)?.provider : undefined));
  const provider = topic.provider ?? historyProvider;
  const unreadCount = useApp((s) => chat.unread(s.state, topic.id));
  const busy = useApp((s) => (s.deleting.has(topic.id) ? "Deleting" : s.stopping.has(topic.id) || s.forceStopping.has(topic.id) || topic.stoppingMs !== undefined ? "Stopping" : s.restarting.has(topic.id) ? "Restarting" : s.renaming.has(topic.id) ? "Renaming" : undefined));
  const selecting = useApp((s) => !!s.selection) && !!onPick && !topic.master;
  const checked = useApp((s) => !!s.selection?.includes(topic.id));
  const under = depth > 0 ? above.split("\n").filter(Boolean).at(-1) : undefined;
  const actions = useChatActions(topic, title, onConfirm, { under });
  const swipe = useSwipeActions(selecting ? {} : actions.swipes);
  // Simple mode: no teams or harness icons.
  const simple = useApp((s) => s.simple);
  const [dragOver, setDragOver] = useState<DropSide>();
  const dragged = useApp((s) => s.dragging === topic.id);
  const canDrag = !selecting && !simple && !topic.master && !!siblings && siblings.length > 1;
  // A drop lands only among the dragged row's own siblings: a manager never among its members.
  const takes = () => !!store.dragging && store.dragging !== topic.id && !!siblings?.includes(store.dragging);
  // One line, as iOS keeps it: the picture, the title, and at the end its counts and where it runs.
  const body = (
    <>
      {selecting && (
        <span className={cx("check", checked && "is-on")} aria-hidden>
          {checked && <Check size={12} strokeWidth={2.5} />}
        </span>
      )}
      {/* State ring around the avatar, bottom-right harness chip; muted dims only the picture. */}
      <ChatMark
        state={topic.state}
        name={title}
        master={topic.master}
        avatar={topic.avatar}
        provider={!simple ? provider : undefined}
        muted={topic.muted}
        dim={away || sandboxDown(topic.sandbox) || (!!topic.shared && topic.shared.state !== "linked")}
      />
      <span className="row__body">
        {unreadCount > 0 && <UnreadDot muted={topic.muted} />}
        <span className="row__title" title={title}>{highlight(title, query)}</span>
        {topic.start ? <StartIcon start={topic.start} className="row__busy" /> : busy && <Spinner size={12} label={busy} className="row__busy" />}
        <span className="row__end">
          <UnreadBadge count={unreadCount} muted={topic.muted} />
          <RowHost place={place} away={awayOn} sandbox={topic.sandbox} />
        </span>
      </span>
    </>
  );
  return (
    <div
      // While choosing, only the chosen rows stand out.
      className={cx("row", "row--chat", selected && !selecting && "is-selected", unreadCount > 0 && "is-unread", topic.muted && "is-muted", topic.master && "row--master", depth > 0 && "row--member", team !== undefined && "row--team", checked && selecting && "is-checked", dragOver && `is-drop-${dragOver}`, dragged && "is-dragged", swipe.className)}
      ref={swipe.ref}
      style={depth > 0 ? { ...swipe.style, "--depth": depth } as React.CSSProperties : swipe.style}
      data-depth={depth || undefined}
      data-flip={[...above.split("\n").filter(Boolean), topic.id].join("/")}
      draggable={canDrag || undefined}
      onDragStart={canDrag ? (event) => {
        event.dataTransfer.effectAllowed = "move";
        event.dataTransfer.setData("text/x-vendetta-topic", topic.id);
        store.setDragging(topic.id);
      } : undefined}
      onDragOver={canDrag ? (event) => {
        if (!takes()) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "move";
        setDragOver(dropSide(event));
      } : undefined}
      onDragLeave={canDrag ? () => setDragOver(undefined) : undefined}
      onDrop={canDrag ? (event) => {
        setDragOver(undefined);
        const dragged = store.dragging ?? event.dataTransfer.getData("text/x-vendetta-topic");
        const next = siblings && dragged ? droppedOrder(siblings, dragged, topic.id, dropSide(event)) : undefined;
        store.setDragging(undefined);
        if (!next) return;
        event.preventDefault();
        void store.reorderAgents(next);
      } : undefined}
      onDragEnd={canDrag ? () => { setDragOver(undefined); store.setDragging(undefined); } : undefined}
      onContextMenu={selecting ? undefined : actions.onContextMenu}
      onPointerDown={(event) => {
        swipe.onPointerDown(event);
        if (!selecting) actions.onPointerDown(event);
      }}
    >
      {swipe.layer}
      {(depth > 0 || (team !== undefined && !folded)) && <TeamRails topic={topic.id} chain={above} open={team !== undefined && !folded} depth={depth} />}
      {selecting ? (
        <button
          type="button"
          className="row__link"
          role="checkbox"
          aria-checked={checked}
          aria-label={`Select ${title}`}
          // Shift chooses a range, never the text between.
          onMouseDown={(e) => e.shiftKey && e.preventDefault()}
          onClick={(e) => onPick?.(topic.id, e)}
        >
          {body}
        </button>
      ) : (
        <a
          className="row__link"
          href={`#/topic/${encodeURIComponent(topic.id)}`}
          aria-current={selected ? "page" : undefined}
          onClick={
            onOpen &&
            ((event) => {
              event.preventDefault();
              onOpen();
            })
          }
        >
          {body}
        </a>
      )}
      {team !== undefined && <TeamStrip topic={topic.id} title={title} team={team} states={states} folded={folded} attention={attention} foldable={foldable} />}
      {!selecting && actions.voice("row__voice")}
      {!selecting && actions.more("row__more")}
      {actions.layers}
    </div>
  );
});
