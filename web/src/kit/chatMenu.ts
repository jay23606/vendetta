// What a chat's actions menu lists, in sections, as the kit decides it (crates/kit/src/chat_menu.rs):
// on a chat row, in the overview, and on the board, where its window's menu puts the chat and a voice note first.
import * as kit from "./rust";
import { type Topic, startable } from "./models";

/** One of a chat's actions; a toggle names what it does now (`unpin`, `unmute`, …). */
export type ChatAction =
  | "open"
  | "voiceNote"
  | "interrupt"
  | "read"
  | "pin"
  | "unpin"
  | "mute"
  | "unmute"
  | "keep"
  | "unkeep"
  | "ephemeral"
  | "notEphemeral"
  | "usage"
  | "terminal"
  | "voiceMode"
  | "rename"
  | "picture"
  | "removeFromManager"
  | "managers"
  | "teamChoices"
  | "stopManaging"
  | "start"
  | "retry"
  | "restart"
  | "pause"
  | "stop"
  | "delete";

export interface ChatMenuItem {
  action: ChatAction;
  title: string;
  /** Stopping and deleting end the agent; both ask first. */
  destructive: boolean;
  enabled: boolean;
  /** Counted on the menu's button: a waiting update for Restart. */
  badge?: string | null;
}

/** Where the menu shows and what the app knows beyond the chat. */
export interface ChatMenuContext {
  /** On the board: Open Chat and a voice note first. */
  window?: boolean;
  /** Interrupt, where the agent's terminal shows. */
  interrupt?: boolean;
  /** Vendetta transcribes voice: voice notes. */
  voice?: boolean;
  /** Voice mode can talk with the chat. */
  voiceMode?: boolean;
  /** The chat, or a manager's team at any depth, has something unread. */
  unread?: boolean;
  /** Its worker is out of reach: read-only. */
  unreachable?: boolean;
  /** The owner pinned its agent. */
  pinned?: boolean;
  /** The manager the row is drawn beneath. */
  under?: string;
  /** Actions on their way to the server. */
  pending?: ChatAction[];
}

/**
 * The chat's menu in sections, a rule between each; `managers` are its managers' chats, `names` their titles.
 */
export function chatMenu(topic: Topic, context: ChatMenuContext, managers: string[] = topic.managers ?? [], names: Record<string, string> = {}): ChatMenuItem[][] {
  const chat = {
    master: topic.master,
    manager: topic.manager,
    managers,
    muted: topic.muted,
    kept: topic.kept,
    ephemeral: topic.ephemeral,
    declared: !!topic.declared,
    startable: startable(topic.declared),
    starting: !!topic.start,
    retry: topic.start?.phase === "failed" && !!topic.start.retry,
    running: topic.state === "running",
    exited: topic.state === "exited",
    shared: topic.shared ? topic.shared.state === "linked" : null,
    stopping: topic.stoppingMs !== undefined,
    update: !!topic.staleBuild,
  };
  return JSON.parse(kit.chatMenu(JSON.stringify(chat), JSON.stringify(context), JSON.stringify(names))) as ChatMenuItem[][];
}
