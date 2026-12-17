// Replays fixtures/kit/turn.json: when a chat's running turn began, as the kit works it out
// over every message the engine holds.
import { describe, expect, it } from "vitest";
import * as chat from "./chatState";
import { elapsedText } from "./models";
import turn from "../../../fixtures/kit/turn.json";

describe("the working line's elapsed time", () => {
  it("reads seconds, then minutes and seconds, then hours and minutes", () => {
    expect(elapsedText(0)).toBe("0s");
    expect(elapsedText(12_400)).toBe("12s");
    expect(elapsedText(80_000)).toBe("1m 20s");
    expect(elapsedText(3_780_000)).toBe("1h 3m");
    expect(elapsedText(-5)).toBe("0s");
  });

  it("counts from the worker's start, else the newest prompt, else when this device saw the turn run", () => {
    for (const item of turn.turnStart) {
      const [state] = chat.apply(chat.emptyState(), {
        type: "snapshot", epoch: "e", seq: 1, device: "d", features: {}, groups: [],
        topics: [{ id: "t", title: "t", state: "running", master: false, manager: false, read: "0", created_ms: 1, muted: false, kept: false, ephemeral: false, reload_pending: false }],
        messages: item.messages, root_read: "0", queues: [],
      });
      expect(chat.turnStart(state, "t", item.seen, item.started ?? undefined), item.case).toBe(item.start);
    }
  });
});
