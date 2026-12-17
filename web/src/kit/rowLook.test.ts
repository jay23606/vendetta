import { describe, expect, it } from "vitest";
import fixture from "../../../fixtures/kit/chat_row.json";
import { type RowFacts, busyWords, rowLook, teamWords } from "./rowLook";
import type { AgentState } from "./models";

// Replays fixtures/kit/chat_row.json, which the kit's own tests and iOS read too.
describe("a chat's row", () => {
  for (const { name, facts, look } of fixture.rows) {
    it(name, () => expect(rowLook(facts as RowFacts)).toEqual(look));
  }
});

describe("a manager's team strip", () => {
  for (const t of fixture.teams) {
    it(t.name, () => {
      const words = teamWords(t.members as AgentState[], t.folded);
      expect([words.summary, words.action, words.spoken]).toEqual([t.summary, t.action, t.spoken]);
      expect(words.counts.map(([s, n]) => `${n} ${s}`)).toEqual(t.counts);
    });
  }
});

describe("marks apart from a row", () => {
  it("are worded as a row's, by the kit", () => {
    const words = busyWords();
    expect([words.deleting, words.stopping, words.forceStopping, words.restarting, words.interrupting, words.renaming]).toEqual(["Deleting", "Stopping", "Force stopping", "Restarting", "Interrupting", "Renaming"]);
    expect([words.muting(false), words.muting(true), words.keeping(false), words.keeping(true)]).toEqual(["Muting", "Unmuting", "Keeping", "No longer keeping"]);
  });
});
