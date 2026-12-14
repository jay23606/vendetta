// The owner's pins: `agents pin`, `projects pin`, and the `pinned` list snapshots and events
// carry, as the worker keeps them (docs/protocol.md, `set_pin`; docs/app-protocol.md, `pinned`).

import type { J } from "./base";
import { emit, later, out } from "./engine";
import { topics } from "./world";

const AGENTS = 256;
const PROJECTS = 64;

/** Agents by chat, in the order pinned; projects by name, in pin order. */
const pinned: { agents: string[]; projects: string[] } = { agents: [], projects: [] };

export function resetPins() {
  pinned.agents.length = 0;
  pinned.projects.length = 0;
}

const copy = () => ({ agents: [...pinned.agents], projects: [...pinned.projects] });

/** The snapshot's `pinned`. */
export const pinnedField = () => ({ pinned: copy() });

function changed() {
  emit({ type: "pinned", ...copy() });
}

/** Sets the pins whole, as `POST /pinned` `{agents?, projects?}` does, and tells every device. */
export function setPins(next: { agents?: string[]; projects?: string[] }) {
  if (next.agents) pinned.agents.splice(0, pinned.agents.length, ...next.agents);
  if (next.projects) pinned.projects.splice(0, pinned.projects.length, ...next.projects);
  changed();
}

/** A deleted chat's agent is no longer pinned. */
export function forgetPin(topic: string) {
  const at = pinned.agents.indexOf(topic);
  if (at < 0) return;
  pinned.agents.splice(at, 1);
  changed();
}

/** A renamed project keeps its pin under its new name. */
export function renamePinned(from: string, to: string) {
  const at = pinned.projects.indexOf(from);
  if (at < 0) return;
  pinned.projects[at] = to;
  changed();
}

/** `set_pin` for one agent or one project: the error, or whether it changed. */
export function setPin(kind: "agents" | "projects", args: J): { error: string } | { changed: boolean } {
  if (typeof args.pinned !== "boolean") return { error: "Missing pinned" };
  if (kind === "agents") {
    const topic = args.topic;
    if (typeof topic !== "string" || !topics[topic]) return { error: "Unknown chat" };
    const at = pinned.agents.indexOf(topic);
    if (!args.pinned) return at < 0 ? { changed: false } : (pinned.agents.splice(at, 1), { changed: true });
    if (at >= 0) return { changed: false };
    if (pinned.agents.length >= AGENTS) return { error: `At most ${AGENTS} agents are pinned; unpin one first` };
    pinned.agents.push(topic);
    return { changed: true };
  }
  const name = args.project;
  if (typeof name !== "string" || !name) return { error: "A project to pin needs a name" };
  const at = pinned.projects.indexOf(name);
  if (!args.pinned) return at < 0 ? { changed: false } : (pinned.projects.splice(at, 1), { changed: true });
  const before = typeof args.before === "string" ? args.before : undefined;
  if (at >= 0 && before === undefined) return { changed: false };
  if (at < 0 && pinned.projects.length >= PROJECTS) return { error: `At most ${PROJECTS} projects are pinned; unpin one first` };
  const previous = pinned.projects.join("\n");
  const rest = pinned.projects.filter((p) => p !== name);
  const place = before === undefined || before === name ? -1 : rest.indexOf(before);
  rest.splice(place < 0 ? rest.length : place, 0, name);
  pinned.projects.splice(0, pinned.projects.length, ...rest);
  return { changed: pinned.projects.join("\n") !== previous };
}

/** Answers `agents pin` and `projects pin`; false for any other request. */
export function handlePins(ws: any, frame: J): boolean {
  if (frame.action !== "pin" || (frame.type !== "agents" && frame.type !== "projects")) return false;
  const result = setPin(frame.type, frame.args ?? {});
  later(() => {
    if ("error" in result) return out(ws, JSON.stringify({ type: `${frame.type}_result`, request: frame.request, action: frame.action, ok: false, uncertain: false, message: result.error }));
    out(ws, JSON.stringify({ type: `${frame.type}_result`, request: frame.request, action: frame.action, ok: true, value: copy() }));
    if (result.changed) changed();
  }, 100);
  return true;
}
