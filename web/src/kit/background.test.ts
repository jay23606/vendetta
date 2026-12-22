import { describe, expect, test } from "vitest";
import type * as Wire from "./wire";
import { engineTopic } from "../test/topic";

const minute = 60_000;
const now = Date.UTC(2026, 11, 2, 12);
const topic = (fields: Partial<Wire.Topic> = {}): Wire.Topic => ({ id: "t1", title: "meals", state: "running", master: false, manager: false, read: "0", created_ms: 0, muted: false, kept: false, ephemeral: false, reload_pending: false, ...fields });

describe("a chat running only for background work", () => {
  test("carries its jobs and when its turn ended, only while running", () => {
    expect(engineTopic(topic({ background: { jobs: 2, since_ms: now - 12 * minute } }))).toMatchObject({ backgroundJobs: 2, backgroundSinceMs: now - 12 * minute });
    expect(engineTopic(topic()).backgroundJobs).toBeUndefined();
    expect(engineTopic(topic({ state: "idle", background: { jobs: 2, since_ms: now } })).backgroundJobs).toBeUndefined();
  });

  test("carries the worker's turn start only while a turn runs", () => {
    expect(engineTopic(topic({ turn_started_ms: now - 15 * minute })).turnStartedMs).toBe(now - 15 * minute);
    expect(engineTopic(topic({ state: "idle", turn_started_ms: now })).turnStartedMs).toBeUndefined();
    expect(engineTopic(topic({ permission_mode: "plan" })).permissionMode).toBe("plan");
    expect(engineTopic(topic({})).permissionMode).toBeUndefined();
    expect(engineTopic(topic({ background: { jobs: 1, since_ms: now }, turn_started_ms: now })).turnStartedMs).toBeUndefined();
  });
});
