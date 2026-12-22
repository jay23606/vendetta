// Which of the words the browser recognises are a turn's, where a turn speaks over a reading.
import { afterEach, expect, test, vi } from "vitest";
import { Transcriber } from "./words";

/** The browser's recogniser on the device: `hears` reports one of its results as it stands. */
class Recognition {
  static last: Recognition;
  static available = async () => "available";
  onresult: ((event: { resultIndex: number; results: unknown[] }) => void) | null = null;
  private results: unknown[] = [];
  constructor() {
    Recognition.last = this;
  }
  start() {}
  abort() {}
  hears(at: number, transcript: string, isFinal = false) {
    this.results[at] = { isFinal, 0: { transcript }, length: 1 };
    this.onresult?.({ resultIndex: at, results: this.results });
  }
}

afterEach(() => vi.unstubAllGlobals());

async function opened() {
  vi.stubGlobal("SpeechRecognition", Recognition);
  const words = new Transcriber("en-US");
  expect(await words.open()).toBe(true);
  words.begin();
  return { words, browser: Recognition.last };
}

test("speech over a reading keeps the words it began with, not the reading's own", async () => {
  const { words, browser } = await opened();
  browser.hears(0, "two agents wait", true);
  browser.hears(1, "stop");
  words.begin(true);
  browser.hears(1, "stop there", true);
  expect(await words.take(1)).toBe("stop there");
});

test("words a turn took never come back as the next one's, however late the browser settles them", async () => {
  const { words, browser } = await opened();
  browser.hears(0, "allow release notes");
  expect(await words.take(1)).toBe("allow release notes");
  // A sound over the reading that follows, with no words made out.
  words.begin(true);
  expect(await words.take(1)).toBe("");
  browser.hears(0, "allow release notes", true);
  words.begin(true);
  expect(await words.take(1)).toBe("");
  browser.hears(1, "mute", true);
  expect(await words.take(1)).toBe("mute");
});

test("words made out before speech was noticed are not the turn's, those still being heard are", async () => {
  const { words, browser } = await opened();
  // Said too quietly to begin a turn.
  browser.hears(0, "allow", true);
  words.begin(true);
  expect(await words.take(1)).toBe("");
  browser.hears(1, "read the");
  words.begin(true);
  expect(words.live).toBe("read the");
  browser.hears(1, "read the first", true);
  expect(await words.take(1)).toBe("read the first");
});
