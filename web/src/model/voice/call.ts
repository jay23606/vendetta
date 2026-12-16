// A voice call (docs/app-protocol.md, Voice conversation): the server's session, and the
// transport module of the kind the provider picked, which carries the audio and the
// provider's events. The kit's session (crates/kit/src/voice/call.rs) decides; this
// carries out what it asks with the transport, the timers, and the store.
import * as kit from "../../kit/rust";
import type * as Wire from "../../kit/wire";

/** What the screen shows: the server's phase, with what this device hears and plays over it. */
export type CallPhase = "starting" | "connecting" | "listening" | "hearing" | "thinking" | "speaking" | "muted" | "ended";

/** The server's reasons, and `failed`: it never started or never connected. */
export type EndReason = Wire.VoiceCallEnd | "failed";

/** The kit's times, in seconds. */
const TIMES = JSON.parse(kit.voiceConstants()) as { closeGrace: number; tick: number; vadHold: number; nudgeQuiet: number; nudgeMaxAge: number; nudgeAnswer: number };
/** When the transport closes, the server's reason may follow this late. */
export const CLOSE_GRACE_MS = TIMES.closeGrace * 1000;
/** One high voice activity score counts this long. */
export const SPEECH_HOLD_MS = TIMES.vadHold * 1000;
export const NUDGE_QUIET_MS = TIMES.nudgeQuiet * 1000;
export const NUDGE_MAX_AGE_MS = TIMES.nudgeMaxAge * 1000;
export const NUDGE_ANSWER_MS = TIMES.nudgeAnswer * 1000;
const TICK_MS = TIMES.tick * 1000;

/** What a transport module tells the call. */
export interface TransportEvents {
  /** Audio started or stopped playing. */
  speaking(on: boolean): void;
  /** The owner spoke over the voice: what was queued is gone. */
  interrupted(): void;
  /** Words the provider heard or spoke. */
  transcript(role: "owner" | "voice", text: string): void;
  /** The transport closed. */
  closed(): void;
  /** It can't go on, saying why: the microphone is unavailable. */
  failed(message: string): void;
  /** A client event for the provider, as `voice_provider`. */
  send(event: Record<string, unknown>): void;
  /** Something the screen shows changed. */
  changed(): void;
}

/** What a transport module reads of the call each tick. */
export interface CallView {
  readonly playing: boolean;
  readonly hearing: boolean;
  readonly thinking: boolean;
}

/** An open transport. */
export interface Transport {
  /** A provider event from `voice_provider`. */
  event(event: Record<string, unknown>): void;
  /** Called every tick and after each change. */
  tick(call: CallView): void;
  setMuted(muted: boolean): void;
  /** 0 to 1. */
  inputLevel(): number;
  /** 0 to 1. */
  outputLevel(): number;
  /** The owner is speaking now. */
  ownerSpeaking(): boolean;
  end(): void | Promise<void>;
}

/** One wire protocol to a provider (`transport.kind`). */
export interface TransportModule {
  kind: string;
  /** Connects with the kind's fields from `voice_started`. */
  open(fields: Record<string, unknown>, events: TransportEvents): Promise<Transport>;
}

export type CallOutcome = { kind: "done"; value: unknown } | { kind: "failed" | "uncertain"; message: string };

export type CallFrame = ({ type: "voice_focus" } & Wire.VoiceCallFocus) | ({ type: "voice_provider" } & Wire.VoiceCallProvider) | ({ type: "voice_stop" } & Wire.VoiceCallStop);

export interface CallHost {
  request(fields: { type: "voice_start" } & Omit<Wire.VoiceCallStart, "request">): Promise<CallOutcome>;
  send(frame: CallFrame): boolean;
  toast(text: string, error?: boolean): void;
  /** The call ended; the store lets it go. */
  ended(call: VoiceCall): void;
}

interface Screen {
  phase: CallPhase;
  session?: string;
  topic?: string;
  agent?: Wire.TopicState;
  playing: boolean;
  hearing: boolean;
  thinking: boolean;
  muted: boolean;
  ending?: EndReason;
  said?: string;
  spoken?: string;
  interruptions: number;
  level: number;
}

type CallAction =
  | { kind: "request"; fields: string }
  | { kind: "open"; transport: string; fields: string }
  | { kind: "send"; frame: string }
  | { kind: "provider"; event: string }
  | { kind: "mute"; on: boolean }
  | { kind: "tickLink" | "startTicks" | "closeLater" | "endLink" | "ended" | "changed" }
  | { kind: "toast"; text: string; error: boolean };

export class VoiceCall implements CallView {
  onChange?: () => void;

  private session: kit.VoiceCallSession;
  private screen: Screen;
  private link?: Transport;
  private timer?: ReturnType<typeof setInterval>;
  /** Resolves once the transport opened or the call ended, for `start`. */
  private settled?: Promise<void>;

  constructor(
    topic: string | undefined,
    private host: CallHost,
    private modules: TransportModule[],
  ) {
    this.session = new kit.VoiceCallSession(
      topic,
      modules.map((m) => m.kind),
    );
    this.screen = JSON.parse(this.session.view()) as Screen;
  }

  get phase(): CallPhase {
    return this.screen.phase;
  }
  /** The agent talked to; undefined for the Master. */
  get topic(): string | undefined {
    return this.screen.topic;
  }
  /** That agent's state, as the server last said. */
  get agent(): Wire.TopicState | undefined {
    return this.screen.agent;
  }
  /** Audio is playing. */
  get playing(): boolean {
    return this.screen.playing;
  }
  /** The owner is speaking. */
  get hearing(): boolean {
    return this.screen.hearing;
  }
  get thinking(): boolean {
    return this.screen.thinking;
  }
  get muted(): boolean {
    return this.screen.muted;
  }
  get ending(): EndReason | undefined {
    return this.screen.ending;
  }
  /** The owner's last words, as the provider heard them. */
  get said(): string | undefined {
    return this.screen.said;
  }
  /** The voice's last words. */
  get spoken(): string | undefined {
    return this.screen.spoken;
  }
  /** For tests: each barge-in. */
  get interruptions(): number {
    return this.screen.interruptions;
  }
  /** 0 to 1, for the orb: the voice while it speaks, the owner otherwise; as of the last tick. */
  get level(): number {
    return this.screen.level;
  }

  private run(json: string, notify = true) {
    const actions = JSON.parse(json) as CallAction[];
    this.screen = JSON.parse(this.session.view()) as Screen;
    let changed = notify;
    for (const action of actions) changed = this.act(action) || changed;
    if (changed) this.onChange?.();
  }

  /** Does what the session asks; true when the screen changed. */
  private act(action: CallAction): boolean {
    switch (action.kind) {
      case "request":
        this.settled = this.host.request(JSON.parse(action.fields)).then((outcome) =>
          outcome.kind === "done" ? this.run(this.session.started(JSON.stringify(outcome.value ?? null), undefined)) : this.run(this.session.started(undefined, outcome.message)),
        );
        return false;
      case "open":
        this.settled = this.open(action.transport, JSON.parse(action.fields));
        return false;
      case "send":
        this.host.send(JSON.parse(action.frame));
        return false;
      case "provider":
        this.link?.event(JSON.parse(action.event));
        return false;
      case "mute":
        this.link?.setMuted(action.on);
        return false;
      case "tickLink":
        this.link?.tick(this);
        return false;
      case "startTicks":
        this.timer = setInterval(() => this.tick(), TICK_MS);
        return true;
      case "closeLater":
        setTimeout(() => this.run(this.session.closeGrace()), CLOSE_GRACE_MS);
        return false;
      case "endLink": {
        const link = this.link;
        this.link = undefined;
        clearInterval(this.timer);
        if (link) void Promise.resolve(link.end()).catch(() => {});
        return true;
      }
      case "toast":
        this.host.toast(action.text, action.error);
        return false;
      case "ended":
        clearInterval(this.timer);
        this.host.ended(this);
        return true;
      case "changed":
        return true;
    }
  }

  private async open(kind: string, fields: Record<string, unknown>) {
    const module = this.modules.find((m) => m.kind === kind);
    let link: Transport;
    try {
      if (!module) throw new Error(`No module for ${kind}`);
      link = await module.open(fields, {
        speaking: (on) => this.run(this.session.speaking(on)),
        interrupted: () => this.run(this.session.interrupted()),
        transcript: (role, text) => this.run(this.session.transcript(role === "owner", text)),
        closed: () => this.run(this.session.closed()),
        failed: (message) => this.run(this.session.failed(message)),
        send: (event) => this.run(this.session.sendProvider(JSON.stringify(event)), false),
        changed: () => this.onChange?.(),
      });
    } catch (error) {
      console.warn("The voice conversation didn't connect", error);
      return this.run(this.session.opened(false));
    }
    if (this.screen.ending) {
      void Promise.resolve(link.end()).catch(() => {});
      return this.run(this.session.opened(true));
    }
    this.link = link;
    this.run(this.session.opened(true));
  }

  /** Asks Vendetta for the call, and connects its transport. */
  async start(): Promise<void> {
    this.run(this.session.start());
    // The request, then the transport's opening, each set what to wait on.
    for (let waited: Promise<void> | undefined; this.settled && this.settled !== waited; ) {
      waited = this.settled;
      await waited;
    }
  }

  /** A `voice` event; another session's is ignored. The first may be any phase. */
  voice(event: Wire.VoiceCall) {
    this.run(this.session.voice(JSON.stringify(event)));
  }

  /** A `voice_provider` event, for the transport. */
  provider({ session, event }: Wire.VoiceCallProvider) {
    if (event && typeof event === "object") this.run(this.session.provider(session, JSON.stringify(event)), false);
  }

  /** Follows the levels, then lets the transport act on them. */
  tick() {
    const link = this.link;
    if (!link) return;
    this.run(this.session.tick(link.inputLevel(), link.outputLevel(), link.ownerSpeaking()), false);
  }

  /** Talks about another agent, or the Master. */
  focus(topic: string | undefined) {
    this.run(this.session.focus(topic), false);
  }

  /** Muted, the provider hears nothing; the voice still speaks. */
  setMuted(on: boolean) {
    this.run(this.session.setMuted(on));
  }

  /** The owner ends it. */
  stop() {
    this.run(this.session.stop());
  }

  /** The app's connection dropped, which ended the call on the server. */
  dropped() {
    this.run(this.session.dropped());
  }
}
