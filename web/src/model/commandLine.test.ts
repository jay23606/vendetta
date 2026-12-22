// Command mode's line in the page: it notes what waits as time passes, for the words that begin before speech is noticed.
// What a word does is the kit's, and tested there.
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as chat from "../kit/chatState";
import type * as Wire from "../kit/wire";
import { CommandLine } from "./commandLine";

const [fixture] = Object.values(import.meta.glob("../../../fixtures/kit/command.json", { eager: true, import: "default" })) as {
  feed: { snapshot: { type: "snapshot" } & Wire.Snapshot };
}[];
const { snapshot } = fixture.feed;
/** One command waits, too long to be read back whole: it is allowed only once it stood in sight. */
const long = snapshot.messages.filter((m) => m.id === "a-2").map((m) => ({ ...m, approval: { ...m.approval, tool: "Bash", code: "echo step; ".repeat(20) } }));
const [state] = chat.apply(chat.emptyState(), { ...snapshot, messages: long });

let line: CommandLine;
let seen: string[];

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "performance"] });
  line = new CommandLine({
    state: () => state,
    away: () => "",
    voice: () => undefined,
    lookingAt: () => undefined,
    press: () => true,
    stopMaster: () => {},
    masterRunning: () => false,
    leave: () => {},
    changed: () => {},
  });
  seen = [];
  line.inSight = () => seen;
  line.start();
});
afterEach(() => {
  line.close();
  vi.useRealTimers();
});

/** Speech is noticed in `turn`, and made out as "allow": the request it answers. */
function allow(turn: number) {
  line.speechBegan(turn);
  expect(line.intercept("allow", turn)).toBe(true);
  return line.pending?.card.message;
}

it("a word is for what stood in sight a moment before speech was noticed", () => {
  vi.advanceTimersByTime(2000);
  seen = ["a-2"];
  vi.advanceTimersByTime(CommandLine.speechLagMs);
  expect(allow(1)).toBeUndefined();
  expect(line.called?.message).toBe("a-2");
  vi.advanceTimersByTime(CommandLine.speechLagMs);
  expect(allow(2)).toBe("a-2");
});

it("a word is for nothing that waits when the line had only just opened", () => {
  seen = ["a-2"];
  expect(allow(1)).toBeUndefined();
});
