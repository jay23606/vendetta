import { afterEach, describe, expect, it, vi } from "vitest";
import * as chat from "./chatState";
import { foldText } from "./rust";
import { INITIAL_SCOPE, MESSAGE_SEARCH_DELAY, NO_MESSAGES, SCOPES, findsMessages, findsTitles, searchMessages } from "./search";

/** `chat.search` before it searched in place, as the reference it must agree with. */
function reference(state: chat.ChatState, query: string): chat.SearchHit[] {
  const q = chat.fold(query.trim());
  if (q.length < 2) return [];
  const hits: chat.SearchHit[] = [];
  for (const [k, list] of Object.entries(state.messages)) {
    if (k !== chat.ROOT_KEY && !state.topics[k]) continue;
    for (const message of list) {
      const text = [message.text, ...(message.responses ?? []), message.transcript ?? ""].join("\n");
      if (chat.fold(text).includes(q)) hits.push({ topic: k || undefined, message, snippet: "" });
    }
  }
  hits.sort((a, b) => b.message.ts - a.message.ts);
  return hits.slice(0, 50);
}

const TEXTS = [
  "Fix the CHECKOUT flow", "check out", "Café au lait", "café au lait", "CAFÉS", "naïve résumé", "Straße", "STRASSE",
  "ﬁle ﬂow", "Kelvin Kelvin", "İstanbul", "fix—now", "“fix” it…", "1️⃣ one", "soft­ware", "emoji 🚀 fix",
  "日本語 fix", "ΣΊΣΥΦΟΣ", "→ deploy ← ✓", "",
];

const wireTopic = (id: string, title: string, muted = false) => ({ id, title, state: "idle", master: false, manager: false, read: "0", created_ms: 0, muted, kept: false, ephemeral: false, reload_pending: false });

/** A state whose engine holds these chats and messages, as a snapshot brings them. */
function snapshotOf(topics: object[], messages: object[]): chat.ChatState {
  return chat.apply(chat.emptyState(), { type: "snapshot", epoch: "e1", seq: 1, device: "d1", features: {}, groups: [], topics, messages, root_read: "0", queues: [] })[0];
}

function stateWith(texts: string[]): chat.ChatState {
  const message = (id: number, fields: object) => ({ id: String(id), topic: "t1", from: "agent", ts: id, kind: "text", text: "", format: "plain", ...fields });
  return snapshotOf(
    [wireTopic("t1", "Fixes")],
    [
      ...texts.map((text, i) => message(i + 1, { text })),
      // The same text as a running turn's response and as a voice note's transcript.
      ...texts.map((text, i) => message(100 + i, { responses: ["step", text], format: "progress" })),
      ...texts.map((text, i) => message(200 + i, { from: "owner", kind: "voice", transcript: text })),
    ],
  );
}

describe("chat list search", () => {
  afterEach(() => vi.useRealTimers());

  it("lists messages in muted chats after the rest, each newest first", () => {
    const message = (id: number, topic: string) => ({ id: String(id), topic, from: "agent", ts: id, kind: "text", text: `fix ${id}`, format: "plain" });
    const state = snapshotOf([wireTopic("t1", "Fixes"), wireTopic("t2", "Member", true)], [message(1, "t1"), message(2, "t1"), message(3, "t2"), message(4, "t2")]);
    const hits = chat.search(state, "fix").map((h) => `${h.topic}:${h.message.ts}`);
    expect(hits).toEqual(["t1:2", "t1:1", "t2:4", "t2:3"]);
    expect(chat.search(state, "fix", { limit: 3 }).map((h) => h.topic)).toEqual(["t1", "t1", "t2"]);
  });

  it("starts on titles", () => {
    expect(INITIAL_SCOPE).toBe("titles");
    expect(SCOPES[0].value).toBe("titles");
    expect(findsTitles("titles") && !findsMessages("titles")).toBe(true);
    expect(!findsTitles("messages") && findsMessages("messages")).toBe(true);
    expect(findsTitles("all") && findsMessages("all")).toBe(true);
  });

  it("searches messages only when they are picked, once typing pauses", () => {
    vi.useFakeTimers();
    const state = stateWith(TEXTS);
    const read = vi.fn(() => state);
    const done = vi.fn();
    // Titles never read the messages, and answer at once.
    searchMessages(read, "fix", "titles", done);
    expect(done).toHaveBeenLastCalledWith(NO_MESSAGES);
    vi.advanceTimersByTime(MESSAGE_SEARCH_DELAY * 4);
    expect(read).not.toHaveBeenCalled();
    expect(done).toHaveBeenCalledTimes(1);
    // Too short a query is no search either.
    searchMessages(read, "f", "messages", done);
    expect(done).toHaveBeenCalledTimes(2);
    for (const scope of ["messages", "all"] as const) {
      done.mockClear();
      searchMessages(read, "fix", scope, done);
      vi.advanceTimersByTime(MESSAGE_SEARCH_DELAY - 1);
      expect(done).not.toHaveBeenCalled();
      vi.advanceTimersByTime(1);
      expect(done).toHaveBeenCalledWith({ query: "fix", hits: chat.search(state, "fix") });
      expect(chat.search(state, "fix").length).toBeGreaterThan(0);
    }
  });

  it("cancels a waiting search when the query changes", () => {
    vi.useFakeTimers();
    const read = vi.fn(() => stateWith(TEXTS));
    const done = vi.fn();
    const cancel = searchMessages(read, "fi", "messages", done);
    vi.advanceTimersByTime(MESSAGE_SEARCH_DELAY / 2);
    cancel();
    searchMessages(read, "fix", "messages", done);
    vi.advanceTimersByTime(MESSAGE_SEARCH_DELAY);
    expect(read).toHaveBeenCalledTimes(1);
    expect(done).toHaveBeenCalledTimes(1);
    expect(done.mock.calls[0][0].query).toBe("fix");
  });

  it("finds what folding every message finds", () => {
    const state = stateWith(TEXTS);
    const queries = ["fix", "FiX", "checkout", "cafe", "café", "cafes", "strasse", "ss", "file", "kelvin", "istanbul", "software", "1 one", "日本", "résumé", "resume", "naive", "σίσυφος", "deploy ←", "zebra"];
    for (const query of queries) expect(chat.search(state, query).map((h) => h.message.id), query).toEqual(reference(state, query).map((h) => h.message.id));
  });

  it("folds as the kit does, lowercasing in place what nothing else changes", () => {
    for (const text of [...TEXTS, "PLAIN ASCII Text", "Ще получите ОБАЖДАНЕ", "→ Deploy ✓ 🚀", "Zürich\nÅngström"]) expect(chat.fold(text), text).toBe(foldText(text));
  });

  it("only lowercases the characters it searches in place", () => {
    // Every character searched without folding folds to its lowercase.
    const ranges: [number, number][] = [[0x00a0, 0x00a0], [0x00d7, 0x00d7], [0x2010, 0x2027], [0x2030, 0x205e], [0x2190, 0x2199], [0x2500, 0x27bf], [0x1f300, 0x1faff]];
    for (const [from, to] of ranges) {
      for (let code = from; code <= to; code++) {
        const char = String.fromCodePoint(code);
        expect(chat.fold(char), code.toString(16)).toBe(char.toLowerCase());
      }
    }
  });
});
