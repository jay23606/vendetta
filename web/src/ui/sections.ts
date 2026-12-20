// The list's sections by state, as the kit makes them from what this device holds of each chat.
import { useEffect, useMemo, useState } from "react";
import * as chat from "../kit/chatState";
import { subtrees, withRows } from "../kit/chatState";
import type { Topic } from "../kit/models";
import { type Section, type SectionKind, type SectionRow, type Sections, type StateChat, listSections } from "../kit/lists";
import { useApp } from "../model/store";

/** What the kit reads of every chat. */
export function stateChats(state: chat.ChatState): StateChat[] {
  return Object.values(state.topics).map((topic) => ({
    topic: topic.id,
    state: topic.state,
    unread: chat.unread(state, topic.id) > 0,
    sinceMs: chat.activity(state, topic) || undefined,
    snoozedUntilMs: topic.snoozedUntilMs,
    settled: !!topic.settled,
    group: topic.group,
    muted: topic.muted,
  }));
}

/** The sections of the list by state (or project), recomputed when a chat changes and when a snooze runs out. */
export function useSections(view: "state" | "project" = "state"): Sections {
  const state = useApp((s) => s.view);
  const [now, setNow] = useState(() => Date.now());
  const sections = useMemo(() => listSections(view, state.list, stateChats(state), now), [view, state, now]);
  // The next snooze to end brings its chat back: look again then, never on a clock.
  const next = useMemo(() => {
    const times = Object.values(state.topics).map((t) => t.snoozedUntilMs ?? 0).filter((t) => t > now);
    return times.length ? Math.min(...times) : 0;
  }, [state, now]);
  useEffect(() => {
    if (!next) return;
    const timer = setTimeout(() => setNow(Date.now()), Math.max(0, next - Date.now()) + 50);
    return () => clearTimeout(timer);
  }, [next]);
  return sections;
}

/** The section of one kind, if the list has it. */
export const sectionOf = (sections: Sections, kind: SectionKind): Section | undefined => sections.sections.find((s) => s.kind === kind);

/** Snoozed or settled by the owner or by a rule, as against an ended chat that is merely over. */
const parked = (topic: Topic | undefined, now: number) => !!topic && (!!topic.settled || (topic.snoozedUntilMs ?? 0) > now);

/**
 * The project tree as the kit orders By project: each project's Needs you blocks first, and the blocks
 * of snoozed and settled chats left out; those follow as the kit's folded sections. Teams, pins and Chats stay as the tree has them.
 * An ended chat nobody settled keeps its place, so a failed start and its Retry stay in view.
 */
export function arrangeProjects(state: chat.ChatState, tree: chat.Tree, sections: Sections, now = Date.now()): { tree: chat.Tree; away: Section[] } {
  const away = sections.sections
    .filter((s) => s.kind === "snoozed" || s.kind === "settled")
    .map((s) => {
      const rows = s.rows.filter((r) => parked(state.topics[r.topic], now));
      return { ...s, rows, count: rows.length };
    })
    .filter((s) => s.rows.length > 0);
  const kit = new Map(sections.sections.filter((s) => s.kind === "project").map((s) => [s.id, s]));
  return {
    away,
    tree: {
      ...tree,
      sections: tree.sections.map((section) => {
        if (!kit.has(section.id)) return section;
        const listed = new Set(kit.get(section.id)!.rows.map((r) => r.topic));
        // As the kit orders a project: blocks that need the owner first, the rest as they were.
        const asks = (block: chat.TreeRow[]) => block.some((row) => ["question", "approval", "limited"].includes(row.topic.state) && !parked(row.topic, now));
        const kept = subtrees(section.rows).filter((block) => listed.has(block[0].topic.id) || block.some((row) => !parked(row.topic, now)));
        const blocks = [...kept.filter(asks), ...kept.filter((block) => !asks(block))];
        return withRows(section, blocks.flat());
      }),
    },
  };
}

/** What line 2 of a flat row starts with: its project, then its manager's name, as the kit's list gives them. */
export function leadOf(state: chat.ChatState, row: SectionRow): string | undefined {
  const manager = row.managedBy ? chat.displayName(state, row.managedBy) : undefined;
  const words = [row.projectName, manager].filter(Boolean);
  return words.length ? words.join(" · ") : undefined;
}

/** A section's chats as the flat list draws them, each with its lead; the Master is not among them. */
export function flatTopics(state: chat.ChatState, section: Section): { topic: Topic; lead?: string }[] {
  return section.rows.flatMap((r) => (state.topics[r.topic] && !state.topics[r.topic].master ? [{ topic: state.topics[r.topic], lead: leadOf(state, r) }] : []));
}
