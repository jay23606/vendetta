// The list's sections by state, as the kit makes them from what this device holds of each chat.
import { useEffect, useMemo, useState } from "react";
import * as chat from "../kit/chatState";
import { type Section, type SectionKind, type Sections, type StateChat, listSections } from "../kit/lists";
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
