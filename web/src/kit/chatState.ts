// The app's synchronized view of the server, merged into local history. The
// shared kit's chat engine (crates/kit/src/chat.rs) holds and changes it, as
// on iOS; this is the copy the views read, brought up to date from the
// engine's report of what each call changed.
import * as kit from "./rust";
import { type AgentState, type ChatRow, type Message, type ProjectGroup, type Resolution, type Topic, arr, obj, parseRefusal, str, topicPlace } from "./models";
import { groupTitle } from "./sharing";
import { type TaskList, parseTaskList } from "./tasks";
import type * as Wire from "./wire";
import { foldText } from "./rust";
import { CHATS } from "./constants";

export const ROOT_KEY = "";

export type QueueItem = Wire.QueueItem;
/** An agent chat's messages waiting for the end of the agent's turn. */
export type MessageQueue = Wire.Queue;

export interface ChatState {
  epoch: string;
  seq: number;
  groups: Record<string, ProjectGroup>;
  topics: Record<string, Topic>;
  messages: Record<string, Message[]>;
  rootRead: number;
  personalHub: boolean;
  /** The server reads replies aloud with a voice service. */
  narration: boolean;
  /** The server rewrites replies for listening, so it wants them whole. */
  narrationRewrite: boolean;
  /** The server transcribes voice: without it, nothing records voice notes. */
  transcription: boolean;
  /** The most voice one send carries, in seconds, as the server last said. */
  voiceMaxSeconds?: number;
  /** The server's Web Push key (base64url), while it offers Web Push. */
  webPushKey?: string;
  /** This device's person is the admin: it manages people. */
  admin?: boolean;
  device?: string;
  /** Messages queued per agent chat for after the agent's turn, as the server holds them. */
  queues: Record<string, MessageQueue>;
  /** Each chat's Progress, by topic, while its agent has a plan. */
  progress: Record<string, Wire.Progress>;
  /** Queued messages a server restart dropped before they were sent. */
  droppedQueues: Record<string, QueueItem[]>;
  /** The chat list in the server's order (docs/app-protocol.md, Chat list), shown as given. */
  list: Wire.ChatList;
  /** The owner's pins: agents as topic IDs in the order pinned, projects by name in pin order. */
  pinned: Pinned;
}

/** The owner's pins, from the snapshot and the `pinned` event. */
export interface Pinned {
  agents: string[];
  projects: string[];
}

// MARK: The engine

/** Each state's engine; an engine changes only from the newest state it made. */
const engines = new WeakMap<ChatState, kit.ChatEngine>();
const heads = new WeakMap<kit.ChatEngine, ChatState>();

function engineOf(state: ChatState): kit.ChatEngine {
  const engine = engines.get(state);
  if (!engine || heads.get(engine) !== state) throw new Error("A chat state changes only from the newest copy its engine made");
  return engine;
}

/** The engine a state reads from, for the kit's readers of the chat (voice mode). */
export function engineReading(state: ChatState): kit.ChatEngine | undefined {
  return engines.get(state);
}

function own(engine: kit.ChatEngine, state: ChatState): ChatState {
  engines.set(state, engine);
  heads.set(engine, state);
  return state;
}

interface Scalars {
  epoch: string;
  seq: number;
  rootRead: number;
  device?: string;
  personalHub: boolean;
  narration: boolean;
  narrationRewrite: boolean;
  transcription: boolean;
  voiceMaxSeconds?: number;
  webPushKey?: string;
  admin: boolean;
}

type KitEffect =
  | { kind: "pass" | "project_files"; index: number | null }
  | { kind: "paired"; device: string; token: string }
  | { kind: "connected" | "resynced" }
  | { kind: "sent"; clientId: string; id: string }
  | { kind: "send_failed"; clientId: string; message: string; reason?: string }
  | { kind: "incoming" | "alerted" | "get_message"; topic: string | null; id: string }
  | { kind: "older"; topic: string | null; id: string }
  | { kind: "unshared"; topic: string; project: string; by: string }
  | { kind: "tasks"; index: number | null }
  | { kind: "rejected"; code: string; message: string }
  | { kind: "toast"; text: string; warning: boolean }
  | { kind: "blob"; id: string; mime: string; data: string; fileName: string | null }
  | { kind: "request_failed"; request: string; message: string }
  | { kind: "result"; request: string; ok: boolean; message: string | null; uncertain: boolean; busy: boolean; reason: string | null; value: unknown }
  | { kind: "narration_part"; request: string; index: number; mime: string; data: string; length: number | null }
  | { kind: "push_registered" | "web_push_registered" | "web_push_unregistered" | "projects" };

type ChatReport = { key: string; gone?: true; order?: string[]; changed: Message[]; updated?: number[]; appended?: number };

/** What one engine call changed, as `crates/kit/src/wasm_chat.rs` reports it. */
interface Report {
  effects: KitEffect[];
  scalars: Scalars;
  topics: Topic[];
  removedTopics: string[];
  groups?: ProjectGroup[];
  queues?: Record<string, MessageQueue>;
  progress?: Record<string, Wire.Progress>;
  dropped?: Record<string, QueueItem[]>;
  list?: Wire.ChatList;
  pinned?: Pinned;
  chats: ChatReport[];
  failed?: string[];
  upto?: number | null;
}

/** The copy with what the report says changed; the same copy when nothing did, and each untouched part the same object. */
function project(state: ChatState, report: Report): ChatState {
  const s = report.scalars;
  const scalars: Partial<ChatState> = {
    epoch: s.epoch,
    seq: s.seq,
    rootRead: s.rootRead,
    device: s.device ?? undefined,
    personalHub: s.personalHub,
    narration: s.narration,
    narrationRewrite: s.narrationRewrite,
    transcription: s.transcription,
    voiceMaxSeconds: s.voiceMaxSeconds ?? undefined,
    webPushKey: s.webPushKey ?? undefined,
    admin: s.admin,
  };
  const same =
    (Object.keys(scalars) as (keyof ChatState)[]).every((k) => state[k] === scalars[k]) &&
    !report.topics.length &&
    !report.removedTopics.length &&
    !report.groups &&
    !report.queues &&
    !report.progress &&
    !report.dropped &&
    !report.list &&
    !report.pinned &&
    !report.chats.length;
  if (same) return state;
  const next: ChatState = { ...state, ...scalars };
  if (report.topics.length || report.removedTopics.length) {
    next.topics = { ...state.topics };
    for (const topic of report.topics) next.topics[topic.id] = topic;
    for (const id of report.removedTopics) delete next.topics[id];
  }
  if (report.groups) next.groups = Object.fromEntries(report.groups.map((g) => [g.id, g]));
  if (report.queues) next.queues = report.queues;
  if (report.progress) next.progress = report.progress;
  if (report.dropped) next.droppedQueues = report.dropped;
  if (report.list) next.list = report.list;
  if (report.pinned) next.pinned = report.pinned;
  if (report.chats.length) {
    next.messages = { ...state.messages };
    for (const chat of report.chats) {
      if (chat.gone) {
        delete next.messages[chat.key];
        continue;
      }
      const old = state.messages[chat.key] ?? [];
      if (chat.order) {
        const byId = new Map(old.map((m) => [m.id, m]));
        for (const m of chat.changed) byId.set(m.id, m);
        next.messages[chat.key] = chat.order.map((id) => byId.get(id)!);
      } else {
        const list = old.slice();
        const updated = chat.updated ?? [];
        updated.forEach((index, i) => (list[index] = chat.changed[i]));
        for (let i = updated.length; i < chat.changed.length; i++) list.push(chat.changed[i]);
        next.messages[chat.key] = list;
      }
    }
  }
  return next;
}

function call(state: ChatState, change: (engine: kit.ChatEngine) => string): [ChatState, Report] {
  const engine = engineOf(state);
  const report = JSON.parse(change(engine)) as Report;
  return [own(engine, project(state, report)), report];
}

export function emptyState(): ChatState {
  return own(new kit.ChatEngine(), {
    epoch: "",
    seq: 0,
    groups: {},
    topics: {},
    messages: {},
    rootRead: 0,
    personalHub: false,
    narration: false,
    narrationRewrite: false,
    transcription: false,
    admin: false,
    queues: {},
    progress: {},
    droppedQueues: {},
    list: {},
    pinned: { agents: [], projects: [] },
  });
}

// MARK: Saving

/** The saved state's format; a state saved in another one starts over from the server. */
export const STATE_VERSION = 3;

interface Saved {
  version: number;
  meta: string;
  chats: Record<string, string>;
}

/** Each chat's saved form, while its list is the same. */
const savedChats = new WeakMap<Message[], string>();

/** The engine's metadata as saved JSON. */
export function saveMeta(state: ChatState): string {
  return engineOf(state).saveMeta();
}

/** One chat's messages as saved JSON, memoized while its `Message[]` reference is unchanged. */
export function saveChat(state: ChatState, key: string, list: Message[] | undefined = state.messages[key]): string {
  if (!list) return "[]";
  let saved = savedChats.get(list);
  if (saved === undefined) {
    saved = engineOf(state).saveChat(key);
    savedChats.set(list, saved);
  }
  return saved;
}

/** Whether every metadata field on `a` and `b` is identical by value (scalars) or reference (objects). */
export function sameMeta(a: ChatState, b: ChatState): boolean {
  return (
    a.epoch === b.epoch &&
    a.seq === b.seq &&
    a.rootRead === b.rootRead &&
    a.device === b.device &&
    a.personalHub === b.personalHub &&
    a.narration === b.narration &&
    a.narrationRewrite === b.narrationRewrite &&
    a.transcription === b.transcription &&
    a.voiceMaxSeconds === b.voiceMaxSeconds &&
    a.webPushKey === b.webPushKey &&
    a.admin === b.admin &&
    a.groups === b.groups &&
    a.topics === b.topics &&
    a.queues === b.queues &&
    a.progress === b.progress &&
    a.droppedQueues === b.droppedQueues &&
    a.list === b.list &&
    a.pinned === b.pinned
  );
}

/** The state as saved: the engine's own form, each chat saved again only once it changed. */
export function saveState(state: ChatState): Saved {
  const chats: Record<string, string> = {};
  for (const [k, list] of Object.entries(state.messages)) chats[k] = saveChat(state, k, list);
  return { version: STATE_VERSION, meta: saveMeta(state), chats };
}

/** Restores a saved state, or undefined when the version or metadata cannot be read. */
export function tryRestoreState(value: unknown): ChatState | undefined {
  const saved = obj(value) as Partial<Saved>;
  if (saved.version !== STATE_VERSION || typeof saved.meta !== "string") return undefined;
  const state = emptyState();
  const engine = engineOf(state);
  if (!engine.loadMeta(saved.meta)) return undefined;
  for (const [k, chat] of Object.entries(obj(saved.chats))) if (typeof chat === "string") engine.loadChat(k, chat);
  const [restored] = call(state, (e) => e.everything());
  return own(engine, restored);
}

export function restoreState(value: unknown): ChatState {
  return tryRestoreState(value) ?? emptyState();
}

/** The reply to a schedule, task, agents, queue, narration, or page request. */
export interface RequestResult {
  request: string;
  ok: boolean;
  value: unknown;
  message?: string;
  /** The request reached Vendetta but nobody knows whether it took effect. */
  uncertain: boolean;
  /** The worker refused it for a project sandbox before anything reached it; `message` says why. */
  reason?: Wire.Refusal;
  /** Refused because too many requests already wait: it ran nothing, and a read may be asked again. */
  busy?: boolean;
}

/** Side effects of applying a server frame, for the UI layer to act on. */
export type Effect =
  | { type: "paired"; device: string; token: string }
  | { type: "rejected"; code: string; message: string }
  | { type: "toast"; text: string; warning?: true }
  | { type: "sendFailed"; clientId: string; message: string; reason?: Wire.Refusal }
  | { type: "sent"; clientId: string; id: string }
  | { type: "incoming"; message: Message }
  /** A live message or edit first brought an agent's alert, as a timer that rang. */
  | { type: "alerted"; message: Message }
  | { type: "blob"; id: string; mime: string; data: string; fileName?: string }
  | { type: "tasks"; list: TaskList }
  | { type: "requestFailed"; request: string; message: string }
  | { type: "result"; result: RequestResult }
  /** One piece of a narration's audio, as soon as the server has it, with the server's estimate of the whole reading's seconds at 1×. */
  | { type: "narrationPart"; request: string; index: number; mime: string; data: string; length?: number }
  | { type: "pushRegistered" }
  | { type: "webPushRegistered" }
  | { type: "webPushUnregistered" }
  /** A connection came online, with a `welcome` or a `snapshot`. */
  | { type: "connected" }
  | { type: "resynced" }
  /** A `progress` event did not apply to the held copy: ask for the message (`get_message`). */
  | { type: "getMessage"; topic?: string; id: string }
  /** Ask for a chat's messages before `before` (`older`): the owner scrolled up to the oldest held, or a snapshot left a gap the server fills. */
  | { type: "older"; topic?: string; before: string }
  /** A project record changed (its name, colour, default place, or checkouts): the projects are read again. */
  | { type: "projects" }
  /** A chat another person shared is gone here: the share ended, its role no longer covers it, or its sharer deleted it. */
  | { type: "unshared"; topic: string; project: string; by: string };

export const key = (topic?: string | null): string => topic ?? ROOT_KEY;

// MARK: Frames

/** Applies a frame from the server, as parsed, with its text when there is one. */
export function apply(state: ChatState, frame: unknown, text?: string): [ChatState, Effect[]] {
  const f = obj(frame);
  const [next, report] = call(state, (e) => e.apply(text ?? JSON.stringify(f)));
  const engine = engineOf(next);
  const events = str(f.type) === "events" ? arr(f.events).map(obj) : [];
  const effects: Effect[] = [];
  const message = (topic: string | null, id: string) => find(next, topic ?? undefined, id);
  for (const effect of report.effects) {
    switch (effect.kind) {
      case "tasks":
        effects.push({ type: "tasks", list: parseTaskList(effect.index === null ? f : (events[effect.index] ?? {})) });
        break;
      case "paired":
        effects.push({ type: "paired", device: effect.device, token: effect.token });
        break;
      case "connected":
      case "resynced":
        effects.push({ type: effect.kind });
        break;
      case "sent":
        effects.push({ type: "sent", clientId: effect.clientId, id: effect.id });
        break;
      case "send_failed": {
        const reason = parseRefusal(effect.reason);
        effects.push({ type: "sendFailed", clientId: effect.clientId, message: effect.message, ...(reason ? { reason } : {}) });
        break;
      }
      case "incoming":
      case "alerted": {
        const found = message(effect.topic, effect.id);
        if (found) effects.push({ type: effect.kind, message: found });
        break;
      }
      case "get_message":
        effects.push({ type: "getMessage", ...(effect.topic ? { topic: effect.topic } : {}), id: effect.id });
        break;
      case "older":
        effects.push(olderEffect(effect));
        break;
      case "unshared":
        effects.push({ type: "unshared", topic: effect.topic, project: effect.project, by: effect.by });
        break;
      case "rejected":
        effects.push({ type: "rejected", code: effect.code, message: effect.message });
        break;
      case "toast":
        effects.push(effect.warning ? { type: "toast", text: effect.text, warning: true } : { type: "toast", text: effect.text });
        break;
      case "blob":
        effects.push({ type: "blob", id: effect.id, mime: effect.mime, data: effect.data, ...(effect.fileName ? { fileName: effect.fileName } : {}) });
        break;
      case "request_failed":
        effects.push({ type: "requestFailed", request: effect.request, message: effect.message });
        break;
      case "result": {
        const reason = parseRefusal(effect.reason);
        const result: RequestResult = { request: effect.request, ok: effect.ok, value: effect.value, message: effect.message ?? undefined, uncertain: effect.uncertain, ...(reason ? { reason } : {}), ...(effect.busy ? { busy: true } : {}) };
        effects.push({ type: "result", result });
        break;
      }
      case "narration_part":
        effects.push({ type: "narrationPart", request: effect.request, index: effect.index, mime: effect.mime, data: effect.data, ...(effect.length !== null ? { length: effect.length } : {}) });
        break;
      case "push_registered":
        effects.push({ type: "pushRegistered" });
        break;
      case "web_push_registered":
        effects.push({ type: "webPushRegistered" });
        break;
      case "web_push_unregistered":
        effects.push({ type: "webPushUnregistered" });
        break;
      case "projects":
        effects.push({ type: "projects" });
        break;
    }
  }
  return [own(engine, next), effects];
}

/**
 * A copy for views with some parts shown otherwise (a list moved ahead of the server, chats read as
 * starting): it reads its state's engine, as the engine's own queries (unread, search) answer it, and
 * never changes it.
 */
export function viewing(state: ChatState, parts: Partial<Pick<ChatState, "list" | "topics">>): ChatState {
  const view = { ...state, ...parts };
  const engine = engines.get(state);
  if (engine) engines.set(view, engine);
  return view;
}

/** The state with the lists the app changes itself ahead of the server (the list, the pins) changed. */
export function withLists(state: ChatState, lists: Partial<Pick<ChatState, "list" | "pinned">>): ChatState {
  return own(engineOf(state), { ...state, ...lists });
}

// MARK: Messages

/** Content keys of the messages held, each with its chat's conversation (its
 *  `fleet_key`, else its id), newest first: a snapshot leaves out transcript
 *  history the client already has, never the same text in another chat. */
export function knownKeys(state: ChatState, limit = 8000): string[] {
  const all = Object.values(state.messages).flat().sort((a, b) => b.ts - a.ts);
  return all
    .flatMap((m) => {
      const conversation = m.topic === undefined ? "" : (state.topics[m.topic]?.fleetKey ?? m.topic);
      return (m.same ?? []).map((key) => `${conversation}/${key}`);
    })
    .slice(0, limit);
}

export function find(state: ChatState, topic: string | undefined, messageId: string): Message | undefined {
  return state.messages[key(topic)]?.find((m) => m.id === messageId);
}

/** A local placeholder for a message being sent. */
export function addOutgoing(
  state: ChatState,
  outgoing: { clientId: string; topic?: string; text: string; kind: Message["kind"]; blobs: Message["blobs"]; replyTo?: string; page?: string } & Pick<Message, "marks" | "marked" | "spoken" | "pageMarks" | "progressItem">,
): ChatState {
  const wire = {
    topic: outgoing.topic,
    ts: Date.now(),
    kind: outgoing.kind,
    text: outgoing.text,
    blobs: outgoing.blobs.map((b) => ({
      id: b.id,
      mime: b.mime,
      size: b.size,
      width: b.width,
      height: b.height,
      file_name: b.fileName,
      duration: b.duration,
      duration_ms: b.durationMs,
      frame_rate: b.frameRate,
      subtitles: b.subtitles,
    })),
    reply_to: outgoing.replyTo,
    ...(outgoing.progressItem ? { progress_item: outgoing.progressItem } : {}),
    page: outgoing.page || undefined,
    ...(outgoing.marks?.length ? { marks: outgoing.marks, marked: outgoing.marked ?? [] } : {}),
    ...(outgoing.spoken?.length ? { spoken: outgoing.spoken } : {}),
    ...(outgoing.pageMarks?.length ? { page_marks: outgoing.pageMarks } : {}),
  };
  return call(state, (e) => e.addOutgoing(outgoing.clientId, JSON.stringify(wire)))[0];
}

/** Removes messages the app presents elsewhere, such as a terminal snapshot shown in a sheet. */
export function removeWhere(state: ChatState, topic: string | undefined, matches: (m: Message) => boolean): ChatState {
  const ids = (state.messages[key(topic)] ?? []).filter(matches).map((m) => m.id);
  return ids.length ? call(state, (e) => e.remove(topic, ids))[0] : state;
}

/**
 * The owner's sends still waiting for Vendetta read as failed, "Not
 * confirmed": a dropped connection hears nothing more of them. Vendetta's
 * echo of one it had after all clears the failure. Sends still uploading
 * go on: their upload resumes on the next connection. With their client IDs.
 */
export function failUnconfirmed(state: ChatState, uploading: string[] = []): [ChatState, string[]] {
  const [next, report] = call(state, (e) => e.failUnconfirmed(uploading));
  return [next, report.failed ?? []];
}

/** The owner's message a send placed in the chat, until Vendetta confirms it. */
export function findLocal(state: ChatState, clientId: string): Message | undefined {
  for (const list of Object.values(state.messages)) {
    const found = list.find((m) => m.clientId === clientId && m.from === "owner");
    if (found) return found;
  }
  return undefined;
}

/** A failed message is only ever resent by the owner, never automatically. */
export function discard(state: ChatState, clientId: string): ChatState {
  return call(state, (e) => e.discard(clientId))[0];
}

/** Forgets the queued messages a server restart dropped from a chat. */
export function forgetDropped(state: ChatState, topic: string): ChatState {
  return call(state, (e) => e.forgetDropped(topic))[0];
}

// MARK: Reading

export function readMarker(state: ChatState, topic?: string): number {
  return topic ? (state.topics[topic]?.read ?? 0) : state.rootRead;
}

function olderEffect(effect: { topic: string | null; id: string }): Effect {
  return { type: "older", ...(effect.topic ? { topic: effect.topic } : {}), before: effect.id };
}

/** Asks for the chat's messages before the oldest held, as the owner scrolls up to it: an `older` effect when the server holds older ones and none are on their way. */
export function loadOlder(state: ChatState, topic: string | undefined): [ChatState, Effect[]] {
  const [next, report] = call(state, (e) => e.loadOlder(topic));
  const effects = report.effects.flatMap((effect) => (effect.kind === "older" ? [olderEffect(effect)] : []));
  return [next, effects];
}

/** The server holds older messages of the chat than those held. */
export function hasOlder(state: ChatState, topic: string | undefined): boolean {
  return engines.get(state)?.hasOlder(topic) ?? false;
}

/** The chat's older messages are on their way. */
export function loadingOlder(state: ChatState, topic: string | undefined): boolean {
  return engines.get(state)?.loadingOlder(topic) ?? false;
}

export function markRead(state: ChatState, topic: string | undefined, upto: number): ChatState {
  if (upto <= readMarker(state, topic)) return state;
  return call(state, (e) => e.markRead(topic, upto))[0];
}

/** Mark everything read and return the server marker to send, if it advanced. */
export function markAllRead(state: ChatState, topic?: string): [ChatState, number | undefined] {
  const [next, report] = call(state, (e) => e.markAllRead(topic));
  return [next, report.upto ?? undefined];
}

/** The marker that marks a chat read, when its newest agent message is past the current one (the engine's rule). */
export function unreadUpto(state: ChatState, topic?: string): number | undefined {
  return engines.get(state)?.unreadUpto(topic) ?? undefined;
}

/** The chats Mark as Read would mark, as the engine says: of `among`, or every chat. */
export function markable(state: ChatState, among?: readonly string[]): string[] {
  return engines.get(state)?.markable(among ? [...among] : undefined) ?? [];
}

/**
 * The chats Mark as Read covers, each once, as the shared kit says: each of
 * `chats` with its team at any depth, wherever its members run, and each of
 * `projects` as entering it shows it, exited and muted chats included.
 */
export function readCovers(state: ChatState, chats: readonly string[] = [], projects: readonly string[] = []): string[] {
  const names = new Set(projects);
  const ids = (state.list.sections ?? []).filter((section) => names.has(sectionTitle(state, section))).map((section) => section.id);
  // A chat no longer listed has nothing to mark.
  return kit.listReadCovers(JSON.stringify({ list: state.list, chats, projects: ids })).filter((id) => !!state.topics[id]);
}

/** What Mark all as read covers, each once, as the shared kit says: the Master, every row in list order, then any chat in no row. */
export function readAll(state: ChatState): string[] {
  return kit.listReadAll(JSON.stringify({ list: state.list, everyone: Object.keys(state.topics).sort() }));
}

/** Each state's counts, asked of its engine once. */
const unreadOf = new WeakMap<ChatState, Record<string, number>>();

/** Every chat with unread messages and how many: one call per state, however many rows read it. */
export function unreadCounts(state: ChatState): Record<string, number> {
  let counts = unreadOf.get(state);
  if (!counts) {
    const engine = engines.get(state);
    counts = engine ? (JSON.parse(engine.unreadCounts()) as Record<string, number>) : {};
    unreadOf.set(state, counts);
  }
  return counts;
}

/** The agent's live messages past the read marker, as the engine counts them; a listed chat's read from the state's counts. */
export function unread(state: ChatState, topic?: string): number {
  if (topic !== undefined && state.topics[topic]) return unreadCounts(state)[topic] ?? 0;
  return engines.get(state)?.unread(topic) ?? 0;
}

/** Unread across agent chats and Master, as the kit counts it (a muted chat counts only what needs the owner); the root command chat is not shown. */
export function totalUnread(state: ChatState): number {
  return engines.get(state)?.totalUnread() ?? 0;
}

export function latest(state: ChatState, topic?: string): Message | undefined {
  const list = state.messages[key(topic)];
  return list?.[list.length - 1];
}

/** What a chat's row says under its title while its agent is in `agent`, from its newest message; none while it holds none. */
export function rowPreview(state: ChatState, topic: string | undefined, agent: AgentState): string | undefined {
  // Once per state and chat: every row asks on each change of the store, and the state rarely changes.
  let known = previews.get(state);
  if (!known) previews.set(state, (known = new Map()));
  const key = `${topic ?? ""}\u0000${agent}`;
  if (known.has(key)) return known.get(key);
  const line = engines.get(state)?.rowPreview(topic, agent) ?? undefined;
  known.set(key, line);
  return line;
}

const previews = new WeakMap<ChatState, Map<string, string | undefined>>();

/** A message sent while a chat's agent works, as the card above the composer shows it (`queued::Card`). */
export interface QueuedCard {
  id: string;
  text: string;
  /** "queue": goes after the turn (`queue` requests); "harness": the agent's harness has it (`press`). */
  waits: "queue" | "harness";
  sending: boolean;
  /** "send_now": `press` n:now; "edit": `queue` edit; "remove": `queue` remove, or `press` n:cancel on a harness card. */
  actions: ("send_now" | "edit" | "remove")[];
}

/** The cards above a chat's composer: waiting messages, then its queue; `paused` when a refused message stopped the queue. */
export function queued(state: ChatState, topic: string | undefined, running: boolean, deliversNow: boolean): { cards: QueuedCard[]; paused: boolean } {
  const json = engines.get(state)?.queued(topic, running, deliversNow);
  return json ? JSON.parse(json) : { cards: [], paused: false };
}

/** The pinned plan as one bar: done of total, the step in hand, and the fill (`plan_bar::PlanBar`); none without a plan. */
export interface PlanBar {
  done: number;
  total: number;
  /** The step in progress, else the first blocked one, else the next; none when the plan is done. */
  step?: string;
  /** That step's status. */
  stepStatus?: "running" | "blocked" | "pending";
  fraction: number;
  finished: boolean;
  blocked: boolean;
}

export function planBar(state: ChatState, topic: string | undefined): PlanBar | undefined {
  const json = engines.get(state)?.planBar(topic);
  return json ? JSON.parse(json) : undefined;
}

/**
 * When a chat's running turn began, as the kit works it out over every message it holds,
 * not only those shown: the worker's `started` whenever it says; else the owner's prompt
 * unless a final reply came after it, never after `seen`, when this device first saw the
 * turn run; else `seen`.
 */
export function turnStart(state: ChatState, topic: string | undefined, seen: number, started?: number): number {
  return engines.get(state)?.turnStart(topic, started, seen) ?? seen;
}

/** A shown message's one-line preview, as a quote or a notification shows it. */
export function preview(state: ChatState, message: Message): string {
  return engines.get(state)?.preview(message.topic, message.id) ?? "";
}

/** What a reply's quote shows of a message the chat shows: its preview and who wrote it. */
export function quote(state: ChatState, message: Message): { quote: string; quoteFrom: string } {
  const json = engines.get(state)?.quote(message.topic, message.id);
  return json ? (JSON.parse(json) as { quote: string; quoteFrom: string }) : { quote: "Message", quoteFrom: "" };
}

/** The prose a message the chat shows reads aloud: a running turn's response without its tool lines while the chat hides them. */
export function spokenText(state: ChatState, message: Message, toolCalls = true): string {
  return engines.get(state)?.spokenText(message.topic, message.id, toolCalls) ?? "";
}

/** Where a push for `topic` and `fleetKey` leads among the chats listed (`crates/kit/src/push.rs`): `{topic}` to open (undefined, the root chat), or "wait". */
export function pushOpen(state: ChatState, topic: string | undefined, fleetKey: string | undefined): { topic?: string } | "wait" {
  const json = engines.get(state)?.pushOpen(topic, fleetKey);
  const open = json ? (JSON.parse(json) as { kind: "open" | "wait"; topic?: string | null }) : { kind: "wait" as const };
  return open.kind === "wait" ? "wait" : open.topic ? { topic: open.topic } : {};
}

/** A message's Markdown, as the kit reads it: its text, or a running turn's responses. */
export function commandMarkdown(state: ChatState, message: Pick<Message, "topic" | "id" | "text">): string {
  return engines.get(state)?.commandMarkdown(message.topic, message.id) ?? message.text;
}

/** Command mode's priority cards, as `crates/kit/src/command.rs` gives them, in JSON. */
export function priorityCardsJson(state: ChatState): string {
  return engines.get(state)?.priorityCards() ?? "[]";
}

/** What the server's voice reads of a message: a turn's responses without its thinking, else its text. */
export function narrationText(state: ChatState, message: Message): string {
  const engine = engines.get(state);
  return engine ? kit.narrationText(engine, message.topic, message.id) : message.text;
}

// MARK: What a chat draws

/** How a chat shows its messages. */
export interface RowsOptions {
  /** How many of the newest rows the window holds. */
  rows: number;
  showThinking: boolean;
  showToolCalls: boolean;
  /** Code changes of a running turn show as diff cards; true when absent. */
  showLiveDiffs?: boolean;
  /** The chat's agent is running a turn. */
  running: boolean;
  /** How much of the agent's work shows (`ViewMode`); "all" when absent. */
  mode?: ViewMode;
}

/** Reply: prompts, final replies, questions and approvals. Normal: tool calls fold into runs. All: every tool call expanded. */
export type ViewMode = "reply" | "normal" | "all";

/** What a chat draws of its messages, as the kit works it out (`crates/kit/src/rows.rs`). */
/** Which card or bubble a message's row draws (`row_look::RowKind`). */
export type RowKind = "note" | "origin" | "thinking" | "timer" | "alert" | "answered" | "resolved" | "progressCard" | "progressUpdate" | "secret" | "approval" | "bubble";

/** How one shown message's row draws, as the kit decides it with the chat's rows (`row_look::MessageLook`). */
export interface MessageLook {
  kind: RowKind;
  /** It starts or ends a run of one sender's messages. */
  first: boolean;
  last: boolean;
  /** The one-line preview of the message it replies to, while the chat holds it, and who wrote that. */
  quote: string | null;
  quoteFrom: string | null;
  /** An answered question's one line (`question::Receipt`). */
  receipt?: AnswerReceipt;
  /** A live question's options numbered with the digit key that picks each; none when it shows no buttons. */
  options?: NumberedOption[];
  /** Picking an option, or its digit key, answers at once. */
  submitsOnPick?: boolean;
  /** Where its Markdown cuts collapsed: from the start, or for live progress from the end. */
  collapse: "start" | "end" | null;
  /** Its other text, or a transcript, as it shows collapsed, when it is long enough to collapse. */
  short: string | null;
  /** Its time, delivery and receipt show under it. */
  footer: boolean;
  edited: boolean;
}

/** An option as its card draws it: its number, the digit key that picks it (1 to 9), and its flags. */
export interface NumberedOption {
  number: number;
  key?: string;
  label: string;
  detail?: string;
  recommended: boolean;
  selected: boolean;
  /** The button data that picks it. */
  data: string;
}

/** "You answered *Per key or per IP?* · Per key": the lead, then each question with its answer. */
export interface AnswerReceipt {
  lead: string;
  items: { question: string; answer: string | null }[];
  text: string;
}

export interface ChatRows {
  /** Where the window starts among the chat's messages. */
  start: number;
  /** Earlier messages exist: "Show earlier" shows. */
  earlier: boolean;
  /** The messages shown, in order; a question thread's carries its `questionRun` and `resolution`. */
  shown: Message[];
  rows: ChatRow[];
  /** The running turn's status and plan, for the working bar. */
  status?: Message;
  /** The shown messages an "Interrupted" mark goes under. */
  interrupted: Set<string>;
  /** How each shown message's row draws, by message, as the kit decides it. */
  looks: Map<string, MessageLook>;
  /** Each row starts a day: the row before it ends on another. */
  days: boolean[];
  /** Routine team update runs, each by the shown message it stands in for. */
  routine: Map<string, RoutineRun>;
}

/** A manager's routine team updates drawn as one collapsed row (`rows::RoutineRun`). */
export interface RoutineRun {
  id: string;
  updates: number;
  /** "3 routine team updates". */
  title: string;
  messages: Message[];
}

/**
 * How a message inside an expanded run draws. The kit looks only at shown messages, so a run's own
 * (cards, the manager's work, its routine replies) get the plain look of their kind.
 */
export function routineLook(m: Message): MessageLook {
  return { kind: m.origin && m.from === "owner" ? "origin" : m.thought ? "thinking" : "bubble", first: true, last: true, quote: null, quoteFrom: null, collapse: m.format === "markdown" ? "start" : m.format === "progress" ? "end" : null, short: null, footer: false, edited: false };
}

type KitThread = { id: string; run: Message[]; ending: Resolution; receiptLine?: AnswerReceipt; asked: { question: Wire.Question; replies: string[] }[]; titles: string[] };

/** The shown messages with each question thread's run and ending on the message it stands in for. */
function threaded(shown: Message[], threads: KitThread[]): Message[] {
  if (!threads.length) return shown;
  const byId = new Map(threads.map((t) => [t.id, t]));
  return shown.map((m) => {
    const thread = byId.get(m.id);
    if (!thread) return m;
    const byRun = new Map(thread.run.map((r) => [r.id, r]));
    const questionAsked = thread.asked.map((a) => ({ page: a.question, replies: a.replies.flatMap((id) => byRun.get(id) ?? []) }));
    return { ...m, questionRun: thread.run, resolution: thread.ending, questionAsked, questionTitles: thread.titles, questionReceipt: thread.receiptLine };
  });
}

/** The reader's time zone, whose calendar days a chat's rows follow: a view's rows are worked out again when it changes. */
export const readerZone = (): string => Intl.DateTimeFormat().resolvedOptions().timeZone;

/** Where the reader's calendar days start, in ms: worked out once per zone, widened as older or newer messages ask. */
const days = { zone: "", starts: [] as number[] };

/** The first index whose start is past `ts`. */
function pastIndex(starts: readonly number[], ts: number): number {
  let low = 0;
  let high = starts.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (starts[mid] > ts) high = mid;
    else low = mid + 1;
  }
  return low;
}

/** Where the reader's days start, from the day of `messages`' oldest to the one after their newest, by the local calendar, whatever a day's length. */
export function dayStarts(messages: readonly Message[]): number[] {
  if (!messages.length) return [];
  let oldest = Infinity;
  let newest = -Infinity;
  for (const m of messages) {
    oldest = Math.min(oldest, m.ts);
    newest = Math.max(newest, m.ts);
  }
  const midnight = (ms: number, step = 0) => {
    const day = new Date(ms);
    day.setDate(day.getDate() + step);
    day.setHours(0, 0, 0, 0);
    return day.getTime();
  };
  const zone = readerZone();
  if (days.zone !== zone || !days.starts.length) Object.assign(days, { zone, starts: [midnight(oldest)] });
  const earlier: number[] = [];
  for (let first = days.starts[0]; first > oldest; ) earlier.push((first = midnight(first, -1)));
  if (earlier.length) days.starts = [...earlier.reverse(), ...days.starts];
  const starts = days.starts;
  while (starts[starts.length - 1] <= newest) starts.push(midnight(starts[starts.length - 1], 1));
  return starts.slice(Math.max(0, pastIndex(starts, oldest) - 1), Math.min(starts.length, pastIndex(starts, newest) + 1));
}

const NO_ROWS: ChatRows = { start: 0, earlier: false, shown: [], rows: [], interrupted: new Set(), looks: new Map(), days: [], routine: new Map() };

/** What a chat draws: the window of its newest `options.rows` rows, each running turn's responses on their own, albums, question threads, the running turn's status, and where "Interrupted" marks go. */
export function rows(state: ChatState, topic: string | undefined, options: RowsOptions): ChatRows {
  const engine = engines.get(state);
  if (!engine) return NO_ROWS;
  const drawn = JSON.parse(engine.rows(topic, options.rows, options.showThinking, options.showToolCalls, options.showLiveDiffs ?? true, options.running, options.mode ?? "all", new Float64Array(dayStarts(state.messages[key(topic)] ?? [])))) as {
    start: number;
    earlier: boolean;
    shown: Message[];
    looks: MessageLook[];
    rows: { id: string; messages: number[]; day: boolean }[];
    status: Message | null;
    threads: KitThread[];
    interrupted: string[];
    routine: RoutineRun[];
  };
  const shown = threaded(drawn.shown, drawn.threads);
  return {
    start: drawn.start,
    earlier: drawn.earlier,
    shown,
    rows: drawn.rows.map((row) => ({ id: row.id, message: shown[row.messages[0]] })),
    status: drawn.status ?? undefined,
    interrupted: new Set(drawn.interrupted),
    looks: new Map(shown.map((m, i) => [m.id, drawn.looks[i]])),
    days: drawn.rows.map((row) => row.day),
    routine: new Map(drawn.routine.map((run) => [run.id, run])),
  };
}

/** How many rows a chat's messages from `from` on draw, as the window counts them. */
export function rowCount(state: ChatState, topic: string | undefined, from: number, options: Omit<RowsOptions, "rows" | "running">): number {
  return engines.get(state)?.rowCount(topic, Math.max(0, from), options.showThinking, options.showToolCalls, options.showLiveDiffs ?? true, options.mode ?? "all") ?? 0;
}

/** A chat's newest `last` messages, each question's resolved menus as one message carrying its `questionRun` and `resolution`. */
export function questions(state: ChatState, topic: string | undefined, last: number): Message[] {
  const engine = engines.get(state);
  if (!engine) return [];
  const { shown, threads } = JSON.parse(engine.questions(topic, last)) as { shown: Message[]; threads: KitThread[] };
  return threaded(shown, threads);
}

export function activity(state: ChatState, topic: Topic): number {
  return latest(state, topic.id)?.ts ?? topic.createdMs;
}

// MARK: Tree and search

/** A chat as its section lists it: beneath its manager, or at the top level. */
export interface TreeRow {
  topic: Topic;
  /** 0 at the top level; beneath its manager, one more than the manager's row: the nearest row above it one level up. */
  depth: number;
  /**
   * The managers it is listed beneath, outermost first, one per level: the last is
   * the manager of this row. A member of several managers has a row beneath each.
   */
  above?: string[];
  /**
   * At the top of its own project, a member none of whose managers run there:
   * its oldest manager's chat, which the row's "Managed by" opens.
   */
  managedBy?: string;
  /** Beneath a manager in another project than its own: the row shows its project. */
  elsewhere?: boolean;
  /** The group it sorts in among its siblings (docs/protocol.md, List order); absent is `live`. */
  band?: Band;
}

/** The groups a project's rows, and each team's, are listed in, top to bottom. */
export type Band = "pinned" | "declared" | "live" | "exited";

/** A row's marks, only those it has. */
function marksOf(row: TreeRow | undefined): Pick<TreeRow, "managedBy" | "elsewhere" | "band"> {
  return { ...(row?.managedBy ? { managedBy: row.managedBy } : {}), ...(row?.elsewhere ? { elsewhere: true } : {}), ...(row?.band && row.band !== "live" ? { band: row.band } : {}) };
}

/** The rows a manual reorder may move `rows[at]` among, by position, itself included: its level's rows beneath the same manager, in its group. */
export function siblings(rows: readonly TreeRow[], at: number): number[] {
  return [...kit.listSiblings(JSON.stringify({ rows: rows.map((r) => ({ depth: r.depth, band: r.band ?? "live" })), at }))];
}

/** The rows with each one's `above` read from where it is listed: the rows above it, one level up each. */
export function placed(rows: readonly TreeRow[]): TreeRow[] {
  const chain: string[] = [];
  return rows.map((row) => {
    chain.length = Math.min(chain.length, row.depth);
    const above = chain.slice(0, row.depth);
    chain[row.depth] = row.topic.id;
    return { ...row, above };
  });
}

/** A key for a row, unique in its list though a member is listed beneath each of its managers. */
export function rowKey(row: TreeRow): string {
  return [...(row.above ?? []), row.topic.id].join("/");
}

export interface TreeSection {
  id: string;
  title: string;
  /** Its chats in list order, each manager's members right beneath it. */
  rows: TreeRow[];
  /** The same chats in the same order, without their depth. */
  topics: Topic[];
  /** The project's group: its sharer and sandbox. */
  group?: ProjectGroup;
}

export interface Tree {
  master?: Topic;
  sections: TreeSection[];
}

/** Whether a list has no agents to show: no Master, and no section but an empty Chats. */
export function noAgents(tree: Tree): boolean {
  return !tree.master && tree.sections.every((s) => s.title === CHATS && !s.topics.length);
}

/** A section listing these rows. */
export function withRows<S extends TreeSection>(section: S, rows: TreeRow[]): S {
  return { ...section, rows, topics: rows.map((row) => row.topic) };
}

/** The deepest a member is listed beneath its managers; one deeper starts again at the top level, with its member tag. */
export const MAX_TEAM_DEPTH = 8;

/** Rows split into blocks, each starting at a row no deeper than the first's, with every row nested beneath it. */
export function subtrees(rows: readonly TreeRow[]): TreeRow[][] {
  const blocks: TreeRow[][] = [];
  const top = rows.length ? Math.min(...rows.map((row) => row.depth)) : 0;
  for (const row of rows) {
    const last = blocks[blocks.length - 1];
    if (row.depth > top && last) last.push(row);
    else blocks.push([row]);
  }
  return blocks;
}

/** A section's rows in teams: each top-level row with every row nested beneath it, at any depth. */
export function teams(rows: TreeRow[]): TreeRow[][] {
  return subtrees(rows);
}

/** Only these rows, a member whose manager is left out listed at the top level with its own members beneath it. */
export function keepRows(rows: TreeRow[], keep: (topic: Topic) => boolean): TreeRow[] {
  /** By level, the row last met there: whether it was kept, and at what depth. */
  const stack: ({ depth: number } | undefined)[] = [];
  const kept: TreeRow[] = [];
  for (const row of rows) {
    stack.length = row.depth;
    if (!keep(row.topic)) {
      stack[row.depth] = undefined;
      continue;
    }
    const parent = row.depth > 0 ? stack[row.depth - 1] : undefined;
    const depth = parent ? parent.depth + 1 : 0;
    stack[row.depth] = { depth };
    kept.push(depth === row.depth ? row : { ...row, depth });
  }
  return placed(kept);
}


/**
 * The server's list (docs/app-protocol.md, Chat list) as a view shows it, in
 * its order, as the shared kit decides it (`crates/kit/src/list_view.rs`):
 * without `exited`, exited chats hidden unless they start again or hold
 * unread messages in a chat that is not muted; with `filter`, only what the
 * search keeps; with `project`, only that project's section, its teams
 * beneath their managers wherever they run; with `once`, each chat once
 * across the list (`dropEmpty`: a section it empties goes). `starting`
 * chats the server still lists as exited read as starting.
 */
export function tree(state: ChatState, filter = "", exited = true, options: { starting?: Iterable<string>; project?: string; once?: boolean; dropEmpty?: boolean } = {}): Tree {
  const starting = new Set(options.starting ?? []);
  // Every chat's unread count in one crossing.
  const counts = unreadCounts(state);
  const chats = Object.values(state.topics).map((t) => ({
    topic: t.id,
    title: t.title,
    place: topicPlace(t)?.full ?? "",
    project: (t.group && state.groups[t.group]?.name) || "Other",
    group: t.group ?? null,
    exited: t.state === "exited",
    starting: starting.has(t.id) || !!t.start,
    muted: !!t.muted,
    unread: t.state === "exited" ? (counts[t.id] ?? 0) : 0,
  }));
  const sections = options.project === undefined ? undefined : (state.list.sections ?? []).filter((section) => sectionTitle(state, section) === options.project).map((section) => section.id);
  const input = { list: state.list, chats, query: filter, exited, sections, once: !!options.once, dropEmpty: !!options.dropEmpty };
  return fromList(state, JSON.parse(kit.listView(JSON.stringify(input))) as Wire.ChatList, starting);
}

/** A section's title as the web shows it: a project shared with this person names its sharer. */
function sectionTitle(state: ChatState, section: Wire.ListSection): string {
  const group = state.groups[section.id];
  return group ? groupTitle(group) : section.title;
}

/** A wire list as the views read it, each row with its chat; rows of chats this client does not hold yet are left out. */
function fromList(state: ChatState, list: Wire.ChatList, starting: ReadonlySet<string>): Tree {
  const topic = (id: string): Topic | undefined => {
    const t = state.topics[id];
    return t && t.state === "exited" && starting.has(id) ? { ...t, state: "starting" } : t;
  };
  const sections = (list.sections ?? []).map((section) => {
    const rows: TreeRow[] = [];
    for (const row of section.rows) {
      const shown = topic(row.topic);
      if (!shown) continue;
      rows.push({ topic: shown, depth: row.depth, ...marksOf({ topic: shown, depth: row.depth, managedBy: row.managed_by, elsewhere: row.elsewhere, band: row.band }) });
    }
    return withRows({ id: section.id, title: sectionTitle(state, section), rows: [], topics: [], ...(state.groups[section.id] ? { group: state.groups[section.id] } : {}) }, placed(rows));
  });
  return { master: list.master ? topic(list.master) : undefined, sections };
}

/** Rows as the kit reads them: `[topic, depth, …]` by index into `topics`. */
export function kitRows(rows: readonly TreeRow[]): { flat: Uint32Array; topics: Topic[] } {
  const flat = new Uint32Array(rows.length * 2);
  rows.forEach((row, i) => {
    flat[2 * i] = i;
    flat[2 * i + 1] = row.depth;
  });
  return { flat, topics: rows.map((row) => row.topic) };
}

/** Rows back from the kit, each with the marks of `source`'s row at its topic index: the rows that went in. */
function fromKitRows(pairs: ArrayLike<number> | [number, number][], topics: Topic[], source: readonly TreeRow[]): TreeRow[] {
  const row = (topic: number, depth: number): TreeRow => ({ topic: topics[topic], depth, ...marksOf(source[topic]) });
  if (Array.isArray(pairs) && Array.isArray(pairs[0])) return placed((pairs as [number, number][]).map(([topic, depth]) => row(topic, depth)));
  const flat = pairs as ArrayLike<number>;
  const rows: TreeRow[] = [];
  for (let i = 0; i + 1 < flat.length; i += 2) rows.push(row(flat[i], flat[i + 1]));
  return placed(rows);
}


/** A project page's teams: those with anyone still running or declared by a file, then those that ended, each team whole. */
export function liveAndEnded(rows: readonly TreeRow[]): { live: TreeRow[]; ended: TreeRow[] } {
  const { flat, topics } = kitRows(rows);
  const split = JSON.parse(kit.treeLiveAndEnded(flat, Uint8Array.from(topics.map((t) => (t.state !== "exited" || !!t.declared || !!t.start ? 1 : 0))))) as { live: [number, number][]; ended: [number, number][] };
  return { live: fromKitRows(split.live, topics, rows), ended: fromKitRows(split.ended, topics, rows) };
}

/**
 * The list as a pin or unpin of `topic` shows it before the server's comes back, as the shared kit moves it:
 * pinned, it follows the level's pinned rows; unpinned, it leads the rest, read as `band` until the server places it.
 */
export function pinMoved(list: Wire.ChatList, topic: string, pinned: boolean, band: Band): Wire.ChatList {
  return JSON.parse(kit.listPinMoved(JSON.stringify({ list, topic, pinned, band }))) as Wire.ChatList;
}

/** The list as a reorder of `topics` (siblings, in the order asked) shows it before the server's comes back, as the shared kit moves it. */
export function moved(list: Wire.ChatList, topics: readonly string[]): Wire.ChatList {
  return JSON.parse(kit.listMoved(JSON.stringify({ list, topics }))) as Wire.ChatList;
}

/** The state with these chats read as starting, as while their conversations resume; the same state when none changes. */
export function starting(state: ChatState, topics: Iterable<string>): ChatState {
  let changed: Record<string, Topic> | undefined;
  for (const id of topics) {
    const topic = state.topics[id];
    if (!topic || topic.state === "starting") continue;
    changed ??= { ...state.topics };
    changed[id] = { ...topic, state: "starting" };
  }
  return changed ? viewing(state, { topics: changed }) : state;
}

export interface SearchHit {
  topic?: string;
  message: Message;
  /** The message's text around the query, plain, as the list previews it. */
  snippet: string;
}

/** Text as a search compares it, ignoring case and diacritics, from the shared kit; text with nothing that folds further is only lowercased, without crossing into it. */
export function fold(text: string): string {
  return FOLDS.test(text) ? foldText(text) : text.toLowerCase();
}

/**
 * A character `fold` may change by more than lowercasing: anything but ASCII,
 * dashes and quotes, arrows, box drawing and symbols, and emoji. Variation
 * selectors are marks, which folding drops.
 */
const FOLDS = /[^\x00-\x7f\u00a0\u00d7\u2010-\u2027\u2030-\u205e\u2190-\u2199\u2500-\u27bf\u{1f300}-\u{1faff}]/u;

/**
 * Messages whose text, responses, or transcript contain the query, ignoring case
 * and diacritics: unmuted chats' first, each newest first, as the engine finds and
 * ranks them, each with its snippet. `topic` keeps one chat's (`null`: the root chat's).
 */
export function search(state: ChatState, query: string, options: { topic?: string | null; limit?: number } = {}): SearchHit[] {
  const engine = engines.get(state);
  if (!engine) return [];
  const scoped = options.topic !== undefined;
  const hits = JSON.parse(engine.searchMessages(query, scoped, options.topic ?? undefined, options.limit ?? 50)) as { topic?: string; id: string; snippet: string }[];
  return hits.flatMap((hit) => {
    const message = find(state, hit.topic, hit.id);
    return message ? [{ ...(hit.topic ? { topic: hit.topic } : {}), message, snippet: hit.snippet }] : [];
  });
}

export function displayName(state: ChatState, topic?: string): string {
  return (topic && state.topics[topic]?.title) || "Vendetta";
}

/** The chat held here a conversation hash names: the one `refs` (the tapped message's) give, else that conversation's, else one another message's refs give (crates/kit/src/references.rs). */
export function referenceTopic(state: ChatState, hash: string, refs?: Wire.Ref[]): string | undefined {
  return engineOf(state).referenceTopic(hash, refs ? JSON.stringify(refs) : undefined) ?? undefined;
}

/** The message a reply's anchor names in a chat: the newest carrying it, else a final reply from before anchors whose text gives it. */
export function referenceReply(state: ChatState, topic: string, anchor: string): string | undefined {
  return engineOf(state).referenceReply(topic, anchor) ?? undefined;
}
