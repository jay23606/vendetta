// A state with the list the server would send for its chats (docs/app-protocol.md, Chat list), computed by
// the same `vendetta-list-order` the worker runs: for tests that build a state from chats alone.
import * as chat from "../kit/chatState";
import { CHATS } from "../kit/constants";
import * as kit from "../kit/rust";

export function served(state: chat.ChatState, inputs: { order?: string[]; pinned?: string[]; projects?: string[]; empty?: [string, string][] } = {}): chat.ChatState {
  const chats = Object.values(state.topics).map((t) => ({ id: t.id, group: t.group ?? null, master: t.master, managers: t.managers ?? [], createdMs: t.createdMs, declared: !!t.declared, exited: t.state === "exited" }));
  const groups = Object.values(state.groups).map((g) => [g.id, g.name]);
  const own = Object.values(state.groups).find((g) => !g.sharedBy && g.name === CHATS);
  const chatsId = own?.id ?? "chats";
  const empty = [[chatsId, CHATS], ...(inputs.empty ?? [])];
  const list = JSON.parse(kit.listOrder(JSON.stringify({ chats, groups, order: inputs.order ?? [], pinned: inputs.pinned ?? state.pinned.agents, projects: inputs.projects ?? state.pinned.projects, empty, chatsId }))) as chat.ChatState["list"];
  return chat.viewing(state, { list });
}
