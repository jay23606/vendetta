// The app's accent taken from the project or team on screen: a board colour made to
// read on the app's pages, and what to draw on it, as the shared kit tunes it.
import { hex } from "./colors";
import * as kit from "./rust";

/** Board colour `index` as the accent in each theme, with what reads on it. */
export function contextAccent(index: number): { light: string; dark: string; onLight: string; onDark: string } {
  const [light, dark] = [kit.contextAccentRgb(index, false), kit.contextAccentRgb(index, true)];
  return { light: hex(light), dark: hex(dark), onLight: hex(kit.accentForegroundRgb(light)), onDark: hex(kit.accentForegroundRgb(dark)) };
}
