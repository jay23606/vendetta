// The slash commands a chat's agent takes, as Vendetta lists them for the
// composer's suggestions: what follows the `/`, what it does, and its arguments.
import * as kit from "./rust";

export interface SlashCommand {
  /** Exactly what follows the `/` when typed: `compact`, `marketing-skills:copywriting`. */
  name: string;
  /** May be empty. */
  description: string;
  /** The arguments it takes, as the provider writes them: `<optional instructions>`. */
  hint?: string;
  /** `builtin`, `user`, `project`, `plugin`, `skill`, `mcp`, `extension`, `prompt`, or `vendetta`. */
  source: string;
}

export interface CommandList {
  /** The running agent listed them itself, rather than Vendetta's table and files. */
  live: boolean;
  commands: SlashCommand[];
}

/** How long a chat's list is reused before it is asked for again. */
export const COMMANDS_TTL = 10 * 60_000;

/** The `commands` reply, as the kit reads it: names trimmed and without their `/`, sources lowercased, each name once (the first); anything that is not an object is not one. */
export function parseCommands(value: unknown): CommandList | undefined {
  const json = kit.slashCommandList(JSON.stringify(value ?? null));
  return json === undefined ? undefined : (JSON.parse(json) as CommandList);
}

/** The command name being typed: the text is `/` and a name with nothing after it yet. */
export function slashQuery(text: string): string | undefined {
  return kit.slashTyping(text);
}

export interface CommandMatch {
  command: SlashCommand;
  /** 0 the name starts with the query, 1 a part after `:`, `-`, or `_` does, 2 the name has it, 3 the description does. */
  rank: number;
  /** The span of the name that matched, `[start, end)`, to show in bold. */
  span?: [number, number];
}

/** The commands matching what follows the `/`: names starting with it, then a part of a name, then any part, then descriptions, each by name. */
export function matchCommands(commands: SlashCommand[], query: string): CommandMatch[] {
  const found = JSON.parse(kit.slashMatching(query, commands.map((c) => c.name), commands.map((c) => c.description))) as { index: number; rank: number; span?: [number, number] }[];
  return found.map(({ index, rank, span }) => ({ command: commands[index], rank, ...(span ? { span } : {}) }));
}

/** The small label a row shows for where a command comes from; none for the agent's own. */
export function sourceBadge(source: string): string | undefined {
  return kit.slashSourceLabel(source);
}
