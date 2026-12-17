// Colour that means something in the lists: each project's colour, and
// each manager's own, the same on every device: the kit decides them.
import * as kit from "./rust";
import type * as Wire from "./wire";

export type ProjectColor = Wire.ProjectColor;

/** `project_colors`' answer: the colours this client can draw, 0 to 11. */
export function parseColors(value: unknown): ProjectColor[] {
  const colors = (value as { colors?: unknown } | null)?.colors;
  return (Array.isArray(colors) ? (colors as Partial<ProjectColor>[]) : []).filter(
    (c): c is ProjectColor => typeof c?.project === "string" && Number.isInteger(c.color) && c.color! >= 0 && c.color! < 12 && (c.person === undefined || typeof c.person === "string"),
  );
}

// MARK: Project and manager colours, from the shared kit (crates/kit/src/colors.rs)

/** Projects' colors run 0 to 11. */
export const PROJECT_COLORS = 12;

/** `0xrrggbb` as `#rrggbb`. */
export function hex(rgb: number): string {
  return "#" + rgb.toString(16).padStart(6, "0");
}

/** What each project color is called, by its number, from the kit as iOS names it: amber round to orange. */
export const PROJECT_COLOR_NAMES: readonly string[] = Array.from({ length: PROJECT_COLORS }, (_, color) => kit.projectColorName(color));

const themeColors = [false, true].map((dark) => Array.from({ length: PROJECT_COLORS }, (_, color) => hex(kit.projectColorRgb(color, dark))));

/** A project's color in this theme, `#rrggbb`, as the kit tunes it to read on the theme's board. */
export function projectColor(color: number, dark: boolean): string {
  return themeColors[dark ? 1 : 0][((color % PROJECT_COLORS) + PROJECT_COLORS) % PROJECT_COLORS];
}

/** A manager's colour index, from its chat id, apart from its project's colour when that is known (the kit's rule). */
export function managerColor(chat: string, project?: number): number {
  return kit.managerColor(chat, project);
}

/** Each of one's own projects' colours, by the name the lists give it; a shared project's is its sharer's. */
export function colorsByProject(colors: readonly ProjectColor[] = []): Map<string, number> {
  const shown = new Map<string, number>();
  for (const kept of colors) if (!kept.person) shown.set(kept.project, kept.color);
  return shown;
}

/** The kept colours with a project's set as `canvas_color` keeps it, so everything drawn in it changes before the server answers; `person` for a shared project. */
export function recolored(colors: readonly ProjectColor[], project: string, color: number, person?: string): ProjectColor[] {
  return [...colors.filter((c) => !(c.project === project && c.person === person)), { project, color, ...(person && { person }) }];
}
