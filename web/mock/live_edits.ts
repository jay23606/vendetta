// Live code-change fixtures for a running turn, from `fixtures/kit/live_edits.json`.
// `/live-edits?topic=T` posts the fixture's running progress message with edits and `edits_link`
// (`&failed=1` adds a failed edit too); `/live-edits?topic=T&delta=1` sends its delta frame.
import liveEditsFixture from "../../fixtures/kit/live_edits.json";
import type { J } from "./base";
import { emit, setState } from "./engine";
import { add, messages, topics } from "./world";

const lastMessage: Record<string, string> = {};

const FAILED_EDIT = {
  key: "kf4",
  status: "failed",
  files: [
    {
      path: "src/config.rs",
      added: 0,
      removed: 1,
      truncated: true,
      lines: ["@ fn load()", "-    timeout: 30,", "     retries: 3,"],
    },
  ],
};

/** Answers `/live-edits`; undefined for any other path. */
export function liveEditsRoute(url: URL): Response | undefined {
  if (url.pathname !== "/live-edits") return undefined;
  const topic = url.searchParams.get("topic") ?? "t1";
  if (!topics[topic]) return new Response("no such topic", { status: 404 });
  if (url.searchParams.has("delta")) {
    const id = lastMessage[topic];
    const held = messages.find((m) => m.id === id);
    if (!held) return new Response("no live edit message", { status: 404 });
    const frame = structuredClone(liveEditsFixture.delta.frame) as J;
    const rev = (held.rev ?? 1) + 1;
    held.responses = [...(held.responses ?? []), ...frame.responses];
    held.rev = rev;
    emit({ ...frame, topic, id: held.id, base: rev - 1, rev, edited: Date.now() });
    return new Response(held.id);
  }
  setState(topic, "running");
  const base = structuredClone(liveEditsFixture.cases[0].messages[0]) as J;
  delete base.id;
  if (url.searchParams.has("failed")) {
    base.responses = [`${base.responses[0]}\n\n⏺ Edit(src/config.rs)\uFDD1kf4\uFDD1`];
    base.edits = [...base.edits, structuredClone(FAILED_EDIT)];
  }
  const message = add({ ...base, topic, ts: Date.now() });
  lastMessage[topic] = message.id;
  emit({ type: "message", message });
  return new Response(message.id);
}

export function resetLiveEdits() {
  for (const k of Object.keys(lastMessage)) delete lastMessage[k];
}
