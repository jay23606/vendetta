// Words stay readable on every ground they sit on, by day and by night: 4.5:1, from the tokens themselves.
import { readFileSync } from "node:fs";
import { describe, expect, test } from "vitest";

const css = readFileSync("src/styles/tokens.css", "utf8");
/** A token's colour by day and by night. */
const token = (name: string) => {
  const found = new RegExp(`--${name}: light-dark\\((#[0-9a-f]{6}), (#[0-9a-f]{6})\\)`).exec(css);
  if (!found) throw new Error(`no --${name}`);
  return [found[1], found[2]];
};
const rgb = (hex: string) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));
/** A see-through token over a ground. */
const over = (name: string, scheme: number, ground: number[]) => {
  const found = [...(new RegExp(`--${name}: light-dark\\((.+)\\);`).exec(css)?.[1] ?? "").matchAll(/rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)/g)][scheme];
  if (!found) throw new Error(`no --${name}`);
  const [r, g, b, share] = found.slice(1).map(Number);
  return [r, g, b].map((v, i) => v * share + ground[i] * (1 - share));
};
const light = (colour: number[]) => {
  const [r, g, b] = colour.map((v) => v / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: number[], b: number[]) => {
  const [low, high] = [light(a), light(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
};

const TONES = ["live", "ready", "ask", "alarm", "limit"].map((tone) => `tone-${tone}-ink`);

describe.each(["day", "night"].map((name, scheme) => ({ name, scheme })))("$name", ({ scheme }) => {
  const colour = (name: string) => rgb(token(name)[scheme]);
  test.each(["ink", "ink-2", "ink-3", ...TONES])("--%s on every ground", (ink) => {
    for (const ground of ["bg", "panel", "rise", "fill"]) expect(contrast(colour(ink), colour(ground)), ground).toBeGreaterThanOrEqual(4.5);
  });
  // The list's rows, a panel's, and a menu's.
  test.each(["ink", "ink-2", "ink-3", ...TONES])("--%s on a hovered row", (ink) => {
    for (const ground of ["bg", "panel", "rise"]) expect(contrast(colour(ink), over("hover", scheme, colour(ground))), ground).toBeGreaterThanOrEqual(4.5);
  });
  test.each(["add", "del"])("--%s on every ground, a hovered row, and its own lines", (ink) => {
    for (const ground of ["bg", "panel", "rise", "fill"]) expect(contrast(colour(ink), colour(ground)), ground).toBeGreaterThanOrEqual(4.5);
    for (const tint of ["hover", `${ink}-ground`]) expect(contrast(colour(ink), over(tint, scheme, colour("panel"))), tint).toBeGreaterThanOrEqual(4.5);
  });
  test.each(TONES)("words on a fill of --%s", (fill) => {
    expect(contrast(colour("on-tone"), colour(fill))).toBeGreaterThanOrEqual(4.5);
  });
});
