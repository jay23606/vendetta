// Words and limits both apps show as they are, from the kit (crates/kit/src/constants.rs).
import * as kit from "./rust";

export const KIT = JSON.parse(kit.kitConstants()) as {
  changedMessage: string;
  trustNote: string;
  shareSummary: string;
  onlySandboxes: string;
  noReply: string;
  updateNote: string;
  voiceSeconds: number;
  /** How long a request's answers take no press once they came to stand where they are. */
  answerGuardMs: number;
  /** How often command mode notes what waits and what is in sight. */
  commandNoteMs: number;
  chats: string;
};

/** The built-in project: the Master and every chat started without a project. Lists show it right below the Master. */
export const CHATS = KIT.chats;
