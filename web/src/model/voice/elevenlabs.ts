// The `elevenlabs-websocket` transport: ElevenLabs' agent WebSocket at the signed URL the
// provider minted, and its nudges, the provider's way to speak first. A nudge is a
// `user_message` with the provider's nonce, sent only when it can't take a turn's place:
// the kit's nudges (crates/kit/src/voice/call.rs) decide when.
import * as kit from "../../kit/rust";
import type { CallView, Transport, TransportEvents, TransportModule } from "./call";

export const KIND = "elevenlabs-websocket";

/** The text a nudge sends ElevenLabs. */
export const nudgeText = (nonce: string) => kit.nudgeText(nonce);
/** A transcript of a nudge, which nobody said. */
export const isNudge = (text: string) => kit.isNudge(text);

/** What ElevenLabs' socket reports. */
export interface SocketEvents {
  speaking(on: boolean): void;
  interrupted(): void;
  transcript(role: "owner" | "voice", text: string): void;
  /** How likely the owner is speaking now, 0 to 1. */
  vad(score: number): void;
  closed(): void;
}

/** ElevenLabs' socket once connected: `@elevenlabs/client` in the app, a stand-in in tests. */
export interface Socket {
  sendUserMessage(text: string): void;
  setMicMuted(muted: boolean): void;
  /** 0 to 1. */
  inputLevel(): number;
  /** 0 to 1. */
  outputLevel(): number;
  end(): void | Promise<void>;
}

export type Connector = (url: string, events: SocketEvents) => Promise<Socket>;

/** Loads the client only when a call starts. */
const connectClient: Connector = async (url, events) => (await import("./elevenlabsClient")).connectElevenLabs(url, events);

export function elevenLabs(connect: Connector = connectClient, now: () => number = Date.now): TransportModule {
  return {
    kind: KIND,
    async open(fields, events) {
      const url = fields.url;
      if (typeof url !== "string" || !/^wss?:\/\//.test(url)) throw new Error("No ElevenLabs URL");
      const transport = new ElevenLabsTransport(events, now);
      transport.socket = await connect(url, transport.socketEvents());
      return transport;
    },
  };
}

export class ElevenLabsTransport implements Transport {
  socket!: Socket;
  private nudges = new kit.VoiceNudges();
  private speech = new kit.OwnerSpeech(undefined);
  private muted = false;

  constructor(
    private events: TransportEvents,
    /** Milliseconds. */
    private now: () => number,
  ) {}

  private get seconds(): number {
    return this.now() / 1000;
  }

  /** Nudges held for quiet. */
  get held(): number {
    return this.nudges.held();
  }

  /** For tests: the nudges sent, in order. */
  get nudged(): string[] {
    return this.nudges.nudged();
  }

  socketEvents(): SocketEvents {
    return {
      speaking: (on) => {
        this.nudges.playing(on);
        this.events.speaking(on);
      },
      interrupted: () => {
        this.nudges.interrupted();
        this.events.interrupted();
      },
      transcript: (role, text) => {
        if (this.nudges.transcript(role === "owner", text, this.seconds)) this.events.transcript(role, text);
      },
      vad: (score) => this.speech.vad(score, this.seconds),
      closed: () => this.events.closed(),
    };
  }

  event(event: Record<string, unknown>) {
    this.nudges.event(JSON.stringify(event), this.seconds);
  }

  /** Follows the owner's level, then sends a held nudge once both sides were quiet long enough and no turn waits. */
  tick(call: CallView) {
    const now = this.seconds;
    this.speech.level(this.inputLevel(), now);
    const tick = JSON.parse(this.nudges.tick(now, call.playing, call.hearing, call.thinking, true)) as { send?: string; changed: boolean };
    if (tick.send) {
      this.socket.sendUserMessage(kit.nudgeText(tick.send));
      this.events.send({ kind: "nudged", nonce: tick.send });
    }
    if (tick.changed) this.events.changed();
  }

  setMuted(muted: boolean) {
    this.muted = muted;
    this.socket.setMicMuted(muted);
  }

  inputLevel() {
    return this.muted ? 0 : this.socket.inputLevel();
  }

  outputLevel() {
    return this.socket.outputLevel();
  }

  ownerSpeaking() {
    return this.speech.speaking(this.seconds);
  }

  end() {
    this.nudges.clear();
    return this.socket.end();
  }
}
