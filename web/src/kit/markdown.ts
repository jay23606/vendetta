// Block structure of agent Markdown, from the shared kit (crates/kit).
import { markdownBlocks, markdownRendered } from "./rust";

export interface ListItem {
  marker: string;
  depth: number;
  text: string;
  checked?: boolean;
}

export type MarkdownBlock =
  | { type: "heading"; level: number; text: string }
  | { type: "paragraph"; text: string }
  | { type: "code"; language?: string; text: string }
  | { type: "quote"; text: string }
  | { type: "list"; items: ListItem[] }
  | { type: "table"; header: string[]; rows: string[][] }
  | { type: "rule" }
  /** A tool call, as a terminal agent shows it: `⏺ Bash(cargo test)`. */
  | { type: "tool"; name: string; detail?: string };

/** The blocks that show collapsed, `start..end`; collapsible once the text is long enough. */
export interface Cut {
  start: number;
  end: number;
  collapsible: boolean;
}

/** A message's blocks and where they cut collapsed: from the start, and for live progress from the end. */
export interface Rendered {
  blocks: MarkdownBlock[];
  start: Cut;
  end: Cut;
}

/** A message's Markdown parsed once, with its cuts (`excerpt::rendered`). */
export function rendered(text: string): Rendered {
  return JSON.parse(markdownRendered(text)) as Rendered;
}

/** The blocks of a message's Markdown, from the shared kit. */
export function blocks(text: string): MarkdownBlock[] {
  return JSON.parse(markdownBlocks(text)) as MarkdownBlock[];
}
