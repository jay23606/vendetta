import { describe, expect, it } from "vitest";
import { projectMove, withPin } from "./support";

const none = { agents: [], projects: [] };

describe("the pins as the worker changes them", () => {
  it("pins an agent at the end, once, and unpins it", () => {
    const one = withPin(none, { agent: "t1", pinned: true });
    expect(withPin(one, { agent: "t2", pinned: true }).agents).toEqual(["t1", "t2"]);
    expect(withPin(one, { agent: "t1", pinned: true })).toBe(one);
    expect(withPin(one, { agent: "t1", pinned: false }).agents).toEqual([]);
    expect(withPin(none, { agent: "t9", pinned: false })).toBe(none);
  });

  it("pins a project before another, at the end, or moves it only when given where", () => {
    const pins = { agents: [], projects: ["a", "b"] };
    expect(withPin(pins, { project: "c", pinned: true, before: "a" }).projects).toEqual(["c", "a", "b"]);
    expect(withPin(pins, { project: "c", pinned: true }).projects).toEqual(["a", "b", "c"]);
    expect(withPin(pins, { project: "a", pinned: true })).toBe(pins);
    expect(withPin(pins, { project: "a", pinned: true, before: "a" }).projects).toEqual(["b", "a"]);
    expect(withPin(pins, { project: "b", pinned: true, before: "a" }).projects).toEqual(["b", "a"]);
    // A `before` not pinned: the end.
    expect(withPin(pins, { project: "a", pinned: true, before: "zz" }).projects).toEqual(["b", "a"]);
    expect(withPin(pins, { project: "a", pinned: false }).projects).toEqual(["b"]);
  });

  it("says a drag's new order as one move", () => {
    expect(projectMove(["a", "b", "c"], ["a", "b", "c"])).toBeUndefined();
    expect(projectMove(["a", "b", "c"], ["c", "a", "b"])).toEqual({ project: "c", before: "a" });
    expect(projectMove(["a", "b", "c"], ["b", "c", "a"])).toEqual({ project: "a", before: "a" });
    expect(projectMove(["a", "b", "c"], ["b", "a", "c"])).toEqual({ project: "b", before: "a" });
    expect(projectMove(["a", "b", "c", "d"], ["a", "c", "d", "b"])).toEqual({ project: "b", before: "b" });
  });
});
