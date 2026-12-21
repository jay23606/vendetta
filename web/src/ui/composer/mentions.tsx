// @mention picker and mention matching helpers for the composer.
import { CircleUser, ListChecks, User } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { type Mention, mentionMatches, personMention, photoMention, photoNumbers } from "../../kit/mentions";
import type { NotePerson } from "../../kit/wire";
import { type Outgoing, store, useApp } from "../../model/store";
import { Spinner, cx } from "../common";
import { usePhotoUrls } from "./attachments";

const mentionKey = (m: Mention) => `${m.kind}:${m.id}`;

/** What the @ word being typed lists, kept current while it shows; none without one. */
export function useMentionMatches(topic: string | undefined, term: string | undefined, attachments: Outgoing[], people: NotePerson[]): Mention[] {
  const open = term !== undefined;
  useApp((s) => open && s.state);
  useApp((s) => open && s.history);
  useApp((s) => open && s.tasks);
  return open ? mentionMatchesFor(topic, term, attachments, people) : [];
}

/**
 * The highlighted row, and what moves it. It is the first until the owner moves it; then it stays on
 * the mention they moved it to, wherever its row goes, or on the nearest row once that one is gone.
 */
export function useHighlight(matches: Mention[], term: string | undefined): [number, (row: number) => void] {
  const [marked, setMarked] = useState<{ term?: string; key: string; row: number }>();
  const held = marked?.term === term ? marked : undefined;
  const found = held ? matches.findIndex((m) => mentionKey(m) === held.key) : 0;
  const active = found >= 0 ? found : Math.max(0, Math.min(held!.row, matches.length - 1));
  const mark = (row: number) => setMarked({ term, key: mentionKey(matches[row]), row });
  useEffect(() => {
    // Another word starts from its first row; the same one from where the mention stands now.
    if (marked && !held) setMarked(undefined);
    else if (held && matches.length && (found < 0 || held.row !== active)) mark(active);
  });
  return [active, mark];
}

/** A shared chat's other people, then the message's own photos, then agents, the chat's project's first, and tasks, matching the @ word being typed. */
export function MentionPicker({ term, matches, attachments, active, setActive, pick }: { term: string; matches: Mention[]; attachments: Outgoing[]; active: number; setActive: (i: number) => void; pick: (m: Mention) => void }) {
  const personalHub = useApp((s) => s.state.personalHub);
  useEffect(() => {
    // Chats' conversation keys come from history; tasks from the hub.
    if (!store.history) store.refreshHistory();
    if (!store.tasks && !store.tasksLoading && personalHub) store.refreshTasks();
  }, [personalHub]);
  const urls = usePhotoUrls(attachments);
  const list = useRef<HTMLUListElement>(null);
  // Another word lists from its first match, wherever the last list was scrolled.
  useEffect(() => {
    if (list.current) list.current.scrollTop = 0;
  }, [term]);
  useEffect(() => {
    list.current?.querySelector(".is-active")?.scrollIntoView({ block: "nearest" });
  }, [active]);
  // Tasks and providers are still on their way: nothing reads as missing yet.
  const loading = useApp((s) => s.historyLoading || s.tasksLoading);
  if (!matches.length && loading) {
    return (
      <p className="mentions mentions--empty muted small">
        <Spinner size={13} label="Loading mentions" /> Loading
      </p>
    );
  }
  if (!matches.length) return <p className="mentions mentions--empty muted small">{term ? `Nothing matches “${term}”` : "No agents or tasks to mention"}</p>;
  return (
    <ul className="mentions" role="listbox" aria-label="Mention" id="mention-list" ref={list}>
      {matches.map((m, i) => (
        <li
          key={mentionKey(m)}
          id={`mention-${i}`}
          role="option"
          aria-selected={i === active}
          className={cx("mention", i === active && "is-active")}
          onPointerDown={(e) => e.preventDefault()}
          // Only the pointer moving moves it, not a row arriving beneath a still one.
          onPointerMove={() => i !== active && setActive(i)}
          onClick={() => pick(m)}
        >
          {m.kind === "person" ? (
            <User size={16} className="mention__icon" aria-hidden />
          ) : m.kind === "photo" ? (
            urls[Number(m.id) - 1] ? <img src={urls[Number(m.id) - 1]} alt="" className="mention__thumb" /> : <span className="mention__thumb" aria-hidden />
          ) : m.kind === "agent" ? (
            <CircleUser size={16} className="mention__icon" aria-hidden />
          ) : (
            <ListChecks size={16} className="mention__icon" aria-hidden />
          )}
          <span className="mention__name">{m.name}</span>
          {m.kind === "person" && <span className="mention__detail">Person</span>}
          {m.details.map((d) => (
            <span key={d} className="mention__detail">
              {d}
            </span>
          ))}
        </li>
      ))}
    </ul>
  );
}

/** The picked mentions with what the app knows now, such as a conversation key that loaded after the pick. */
export function currentMentions(mentioned: Mention[]): Mention[] {
  const fresh = store.mentions();
  return mentioned.map((m) => fresh.find((f) => f.kind === m.kind && f.id === m.id && f.name === m.name) ?? m);
}

/** What @ lists in `topic`: a shared chat's people first, then the message's photos, by their place among its attachments, then agents, the chat's project's first, and tasks. */
function mentionMatchesFor(topic: string | undefined, term: string, attachments: Outgoing[], people: NotePerson[]): Mention[] {
  const first = [...people.map(personMention), ...photoNumbers(attachments).map(photoMention)];
  const found: Mention[] = [];
  for (const mention of [...first, ...store.mentions(topic)]) {
    if (found.length === 30 + first.length) break;
    if (mentionMatches(mention, term)) found.push(mention);
  }
  return found;
}
