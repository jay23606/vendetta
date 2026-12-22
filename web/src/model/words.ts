// Command mode's words on this device: the browser's on-device speech
// recognition. What a word does is the kit's (`model/commandLine.ts`).

/** A timer's milliseconds: `VENDETTA_TEST.NAME_MS` on the page when a test set it, else `fallback`. */
export function testMs(name: string, fallback: number): number {
  const set = (globalThis as { VENDETTA_TEST?: Record<string, unknown> }).VENDETTA_TEST?.[`${name}_MS`];
  return typeof set === "number" && set >= 0 ? set : fallback;
}

// MARK: Transcriber

interface Alternative {
  transcript: string;
}
interface Result {
  isFinal: boolean;
  0: Alternative;
  length: number;
}
interface ResultEvent {
  resultIndex: number;
  results: ArrayLike<Result>;
}
interface Recognition {
  continuous: boolean;
  interimResults: boolean;
  lang: string;
  processLocally?: boolean;
  onresult: ((event: ResultEvent) => void) | null;
  onend: (() => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  start(track?: MediaStreamTrack): void;
  stop(): void;
  abort(): void;
}
interface RecognitionClass {
  new (): Recognition;
  available?(options: { langs: string[]; processLocally: boolean }): Promise<string>;
  install?(options: { langs: string[]; processLocally: boolean }): Promise<boolean>;
}

/**
 * The words the owner says, recognised on this device by the browser's own
 * speech recognition, never a cloud service: it runs for the whole line, and a
 * turn takes what was said since it began. Where the browser cannot recognise
 * on the device, `available` is false and no words are matched.
 */
export class Transcriber {
  available = false;
  /** What is being heard now, for the line. */
  live = "";
  onChange?: () => void;
  /** Each result once the browser settles it, whatever the turn. */
  onFinal?: (text: string) => void;
  private recognition?: Recognition;
  private on = false;
  /** Every result this session, final or not, as the browser numbered them. */
  private results: { text: string; final: boolean }[] = [];
  /** Results before this one belong to an earlier turn. */
  private from = 0;
  private waiters: (() => void)[] = [];

  constructor(private readonly lang = typeof navigator === "undefined" ? "en-US" : navigator.language || "en-US") {}

  private static get engine(): RecognitionClass | undefined {
    const g = globalThis as { SpeechRecognition?: RecognitionClass; webkitSpeechRecognition?: RecognitionClass };
    return g.SpeechRecognition ?? g.webkitSpeechRecognition;
  }

  /** Starts recognising on the device, from the line's own echo-cancelled track where the browser takes one. */
  async open(track?: MediaStreamTrack): Promise<boolean> {
    const Engine = Transcriber.engine;
    if (!Engine) return false;
    const options = { langs: [this.lang], processLocally: true };
    try {
      // Only on-device recognition: the owner's voice never goes to a speech service.
      if (!Engine.available) return false;
      let status = await Engine.available(options);
      if (status === "downloadable" && Engine.install) status = (await Engine.install(options).catch(() => false)) ? "available" : status;
      if (status !== "available") return false;
    } catch {
      return false;
    }
    this.on = true;
    this.available = true;
    this.run(track);
    return true;
  }

  private run(track?: MediaStreamTrack) {
    const Engine = Transcriber.engine;
    if (!this.on || !Engine) return;
    const recognition = new Engine();
    recognition.continuous = true;
    recognition.interimResults = true;
    recognition.lang = this.lang;
    recognition.processLocally = true;
    const base = this.results.length;
    recognition.onresult = (event) => {
      for (let i = event.resultIndex; i < event.results.length; i++) {
        const result = event.results[i];
        const was = this.results[base + i];
        const text = result[0]?.transcript ?? "";
        this.results[base + i] = { text, final: result.isFinal };
        if (result.isFinal && !was?.final) this.onFinal?.(text);
      }
      this.live = this.turnText();
      this.onChange?.();
      if (this.settled()) this.wake();
    };
    recognition.onerror = () => {};
    // Recognition stops on its own after a while: it starts again while the line is open.
    recognition.onend = () => {
      for (const r of this.results) r.final = true;
      this.wake();
      if (this.recognition === recognition) setTimeout(() => this.run(track), 100);
    };
    this.recognition = recognition;
    try {
      if (track) recognition.start(track);
      else recognition.start();
    } catch {
      try {
        recognition.start();
      } catch {
        this.recognition = undefined;
      }
    }
  }

  /** A turn begins: what was heard before is not part of it, but a result still being heard is (`keepCurrent`: speech is
   * noticed), unless the turn before took its words already. */
  begin(keepCurrent = false) {
    const pending = keepCurrent ? this.results.findIndex((r, i) => i >= this.from && r?.final === false) : -1;
    this.from = pending >= 0 ? pending : this.results.length;
    this.live = this.turnText();
    this.onChange?.();
  }

  private turnText(): string {
    return this.results
      .slice(this.from)
      .map((r) => r?.text ?? "")
      .join(" ")
      .replace(/\s+/g, " ")
      .trim();
  }

  private settled(): boolean {
    return this.results.slice(this.from).every((r) => !r || r.final);
  }

  private wake() {
    const waiters = this.waiters;
    this.waiters = [];
    for (const w of waiters) w();
  }

  /** What was said this turn, once the browser settled it or after `wait` ms; the next turn starts after it. */
  async take(wait = testMs("VOICE_WORDS", 700)): Promise<string> {
    if (!this.available) return "";
    if (!this.settled() || this.results.length <= this.from) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, wait);
        this.waiters.push(() => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
    const text = this.turnText();
    this.from = this.results.length;
    this.live = "";
    return text;
  }

  close() {
    this.on = false;
    const recognition = this.recognition;
    this.recognition = undefined;
    recognition?.abort();
    this.wake();
  }
}
