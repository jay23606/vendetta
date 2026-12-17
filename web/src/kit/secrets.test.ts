// The secret card's words come from the kit (cases: fixtures/kit/secret_cards.json); these check the web's path to them.
import { beforeEach, describe, expect, it } from "vitest";
import { setKnownHarnesses } from "./harnesses";
import { isolated, secretWords, timeLeft } from "./secrets";
import type * as Wire from "./wire";

const iso = (text: string) => `\u2068${text}\u2069`;

beforeEach(() => setKnownHarnesses([{ id: "claude", name: "Claude", capabilities: [], efforts: [], launchable: true, running: true }]));

const read: Wire.SecretCard = {
  request: "r1",
  access: "read",
  requester: { name: "Y\u200Bou\u202E", provider: "claude", project: "vendetta" },
  items: [{ reference: "pass://Agents/GitHub PAT/password", provider: "Proton Pass", vault: "Agents", title: "GitHub PAT", kind: "login", field: "password" }],
  reason: "publish \u202Ev1.2",
  expires_ms: 1_000,
  choices: [{ scope: "session", label: "This session", data: "a" }],
  deny: "d",
};

describe("secret cards, in the kit's words", () => {
  it("names who asks for what, under one text rule", () => {
    const words = secretWords(read);
    expect(words.agent).toBe(`“${iso("You")}”`);
    expect(words.verb).toBe("asks for");
    expect(words.what).toBe(iso("GitHub PAT"));
    expect(words.requester).toBe(`${iso("Claude")} · ${iso("vendetta")}`);
    expect(words.reason).toBe("publish v1.2");
    expect(words.words_label).toBe("In the agent's words");
    expect(secretWords({ ...read, decision: { state: "allowed", scope: "once", vault: "Ops" } }).outcome).toBe(`Allowed · once · to ${iso("Ops")}`);
  });

  it("isolates text and counts down", () => {
    expect(isolated("a\u2066b\u200Dc")).toBe(iso("abc"));
    expect(timeLeft(61_000, 1_000)).toBe("1 min left");
    expect(timeLeft(1_000, 1_000)).toBe("expiring");
  });
});

describe("a card the kit cannot read", () => {
  it("still names its agent under the text rule", () => {
    const words = secretWords({ requester: { name: "Dep\u202Eloy" } } as unknown as Parameters<typeof secretWords>[0]);
    expect(words.agent).toBe(`“${iso("Deploy")}”`);
    expect(words.items).toEqual([]);
  });
});
