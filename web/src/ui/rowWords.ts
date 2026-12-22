// What a chat says beside its title wherever it is listed: what it waits for, its team at work, its subagents.
import * as chat from "../kit/chatState";
import { type RowWords, rowWords } from "../kit/lists";
import type { AgentState, Topic } from "../kit/models";
import { teamStates } from "../kit/teams";
import { useApp } from "../model/store";
import { useMinute } from "./minute";

/** `state` as the row shows it: unknown while its host is out of reach. */
export function useRowWords(topic: Topic | undefined, state: AgentState | undefined = topic?.state): RowWords {
  const preview = useApp((s) => (topic && (state === "question" || state === "approval") ? chat.rowPreview(s.state, topic.id, topic.state) : undefined));
  const approval = useApp((s) => (topic && state === "approval" ? chat.latest(s.state, topic.id)?.approval : undefined));
  const team = useApp((s) => (topic && !topic.master ? teamStates(s.state, topic.id).join(",") : ""));
  const minute = useMinute();
  return rowWords({
    state,
    preview,
    call: approval && { name: approval.tool, detail: approval.code ?? approval.path },
    resetsMs: state === "limited" ? topic?.limitResetsMs : undefined,
    nowMs: state === "limited" ? minute * 60_000 : 0,
    team: team ? (team.split(",") as AgentState[]) : [],
    subagents: topic?.subagents?.length ?? 0,
  });
}

/** What a row says on its middle line: what it waits for, or a finished chat's last words while they are unread. */
export function useSays(topic: Topic, words: RowWords, unread: boolean): string | undefined {
  const last = useApp((s) => (!words.ask && (topic.master || (unread && topic.state === "idle")) && !topic.start ? chat.rowPreview(s.state, topic.id, topic.state) : undefined));
  return words.ask ?? last;
}

/** How a screen's agents stand, in its title bar: "3 need you · 2 working". */
export const standing = (asking: number, working: number): string => [asking > 0 && `${asking} ${asking === 1 ? "needs" : "need"} you`, working > 0 && `${working} working`].filter(Boolean).join(" · ");
