// The kit's words, as the web fills and keeps them, read as fixtures/kit/people.json says.
import { describe, expect, it } from "vitest";
import people from "../../../fixtures/kit/people.json";
import { ago, fileSize, loginName, loginSource, subagentStatus } from "./words";

describe("the kit's words", () => {
  it("fills ages as the clock ticks, as the kit words them", () => {
    const now = 1_700_000_000_000;
    for (const time of people.times) expect(ago(now - time.delta, now), String(time.delta)).toBe(time.ago);
    expect(ago(0, now)).toBe("");
  });

  it("names logins, subagents and file sizes", () => {
    expect(loginName("codex")).toBe("Codex");
    expect(loginSource("coordinator")).toBe("Coordinator");
    expect(subagentStatus("pending")).toBe("Starting");
    for (const size of people.sizes) expect(fileSize(size.bytes)).toBe(size.text);
  });
});
