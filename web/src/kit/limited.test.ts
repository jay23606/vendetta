import { describe, expect, test } from "vitest";
import { agentState, idleLike, needsAttention, stateLabel, takesInput } from "./models";
import type * as Wire from "./wire";
import { engineTopic } from "../test/topic";

const minute = 60_000;
const now = Date.UTC(2026, 11, 1, 12);
const topic = (fields: Partial<Wire.Topic> = {}): Wire.Topic => ({ id: "t1", title: "meals", state: "limited", master: false, manager: false, read: "0", created_ms: 0, muted: false, kept: false, ephemeral: false, reload_pending: false, ...fields });

describe("a chat at its usage limit", () => {
  test("is its own state: Usage limit, never needing the owner or idle, and it takes a prompt", () => {
    expect(agentState("limited")).toBe("limited");
    expect(stateLabel.limited).toBe("Usage limit");
    expect(needsAttention("limited")).toBe(false);
    expect(idleLike("limited")).toBe(false);
    expect(takesInput("limited")).toBe(true);
  });

  test("carries when its limit resets, only while limited", () => {
    expect(engineTopic(topic({ limit_resets_ms: now + 130 * minute }))).toMatchObject({ state: "limited", limitResetsMs: now + 130 * minute });
    expect(engineTopic(topic()).limitResetsMs).toBeUndefined();
    expect(engineTopic(topic({ state: "idle", limit_resets_ms: now + 130 * minute })).limitResetsMs).toBeUndefined();
  });
});
