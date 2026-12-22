// Both apps draw with the same colours: iOS's Quiet.swift against tokens.css, in light and dark.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");
const css = read("./tokens.css");
const swift = read("../../../ios/App/Sources/Views/Quiet.swift");
const live = read("../../../ios/Packages/VendettaKit/Sources/LiveActivity/LivePalette.swift");

/** Red, green, blue, and how opaque, 0 to 255 and 0 to 1. */
type Colour = [number, number, number, number];
type Mode = "light" | "dark";

/** iOS's name for each of the web's tokens. */
const PAIRS: Record<string, string> = {
  paper: "panel", paper2: "rise", paper3: "fill", ink: "ink", ink2: "ink-2", muted: "ink-3", rule: "line",
  live: "tone-live", ready: "tone-ready", ask: "tone-ask", alarm: "tone-alarm", limit: "tone-limit",
  liveInk: "tone-live-ink", readyInk: "tone-ready-ink", askInk: "tone-ask-ink", alarmInk: "tone-alarm-ink", limitInk: "tone-limit-ink",
  onTone: "on-tone", bar: "bar-low", mine: "mine", owner: "owner", ownerEdge: "owner-edge", codeInk: "code-ink", codeGround: "code",
  codeKeyword: "tok-keyword", codeString: "tok-string", codeNumber: "tok-number", codeType: "tok-type",
  kindRead: "kind-read", kindEdit: "kind-edit", kindWeb: "kind-web", kindAgent: "kind-agent", thinking: "kind-think",
  add: "add", remove: "del", diffAdd: "add-ground", diffRemove: "del-ground",
};
/** iOS's alone: a fainter ink than the web's faintest, and a control's edge. */
const IOS_ONLY = ["faint", "rule2"];

const hex = (digits: string): Colour => [0, 2, 4].map((at) => Number.parseInt(digits.slice(at, at + 2), 16)).concat(1) as Colour;

/** Every `dynamicUI(light, dark, alpha:)` in Quiet.swift by its name, without the UIKit twin's `UI`. */
const ios = new Map(
  [...swift.matchAll(/static let (\w+?)(?:UI)? = (?:Color\(uiColor: )?dynamicUI\(0x(\w{6}), 0x(\w{6})(?:, alpha: \(([\d.]+), ([\d.]+)\))?\)/g)].map(
    ([, name = "", light = "", dark = "", over, under]) => {
      const colour = (digits: string, alpha?: string): Colour => [...(hex(digits).slice(0, 3) as [number, number, number]), Number(alpha ?? 1)];
      return [name, { light: colour(light, over), dark: colour(dark, under) }] as const;
    },
  ),
);

/** A token's own words: what `:root` says, or the light mode's block where it says it again. */
function said(name: string, mode: Mode): string {
  const [root = "", day = ""] = css.split(':root[data-mode="light"]');
  const find = (block: string) => block.match(new RegExp(`--${name}:\\s*([^;]+);`))?.[1]?.trim();
  const value = (mode === "light" ? find(day) : undefined) ?? find(root);
  if (!value) throw new Error(`tokens.css has no --${name}`);
  return value;
}

/** The parts of `a, b` outside any bracket. */
function parts(words: string): string[] {
  let depth = 0;
  const out = [""];
  for (const char of words) {
    if (char === "(") depth++;
    if (char === ")") depth--;
    if (char === "," && depth === 0) out.push("");
    else out[out.length - 1] += char;
  }
  return out.map((part) => part.trim());
}

function web(words: string, mode: Mode): Colour {
  const token = words.match(/^var\(--([\w-]+)\)$/);
  if (token) return web(said(token[1] ?? "", mode), mode);
  const pair = words.match(/^light-dark\((.+)\)$/s);
  if (pair) return web(parts(pair[1] ?? "")[mode === "light" ? 0 : 1] ?? "", mode);
  if (words.startsWith("#")) return hex(words.slice(1));
  const rgb = words.match(/^rgb\((\d+) (\d+) (\d+) \/ ([\d.]+)\)$/);
  if (rgb) return rgb.slice(1).map(Number) as Colour;
  const mix = words.match(/^color-mix\(in oklab, (.+)\)$/s);
  if (mix) {
    const [first = "", second = ""] = parts(mix[1] ?? "");
    const at = first.lastIndexOf(" var(");
    const share = Number.parseFloat(said(first.slice(at + 7, -1), mode)) / 100;
    const [r, g, b] = web(first.slice(0, at), mode);
    if (second === "transparent") return [r, g, b, share];
    return mixed([r, g, b, 1], web(second, mode), share);
  }
  throw new Error(`a colour this test can't read: ${words}`);
}

/** `share` of `a` in `b`, as `color-mix(in oklab, …)` has it. */
function mixed(a: Colour, b: Colour, share: number): Colour {
  const linear = (value: number) => (value / 255 <= 0.04045 ? value / 255 / 12.92 : ((value / 255 + 0.055) / 1.055) ** 2.4);
  const lab = (colour: Colour) => {
    const [r, g, bl] = [linear(colour[0]), linear(colour[1]), linear(colour[2])];
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * bl);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * bl);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * bl);
    return [
      0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
      1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
      0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ] as const;
  };
  const [one, two] = [lab(a), lab(b)];
  const at = (index: 0 | 1 | 2) => one[index] * share + two[index] * (1 - share);
  const l = (at(0) + 0.3963377774 * at(1) + 0.2158037573 * at(2)) ** 3;
  const m = (at(0) - 0.1055613458 * at(1) - 0.0638541728 * at(2)) ** 3;
  const s = (at(0) - 0.0894841775 * at(1) - 1.291485548 * at(2)) ** 3;
  const byte = (value: number) => Math.round(255 * (value <= 0.0031308 ? 12.92 * value : 1.055 * value ** (1 / 2.4) - 0.055));
  return [
    byte(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    byte(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    byte(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
    1,
  ];
}

/** The same, a mixed colour rounded either way. */
const near = (want: Colour, got: readonly number[]) => want.every((value, at) => Math.abs(value - (got[at] ?? -9)) <= (at < 3 ? 1 : 0.001));

describe("the apps' colours", () => {
  it("names every colour of iOS's", () => {
    expect([...ios.keys()].sort()).toEqual([...Object.keys(PAIRS), ...IOS_ONLY].sort());
  });

  it.each(Object.entries(PAIRS))("%s is the web's --%s", (name, token) => {
    for (const mode of ["light", "dark"] as const) {
      const want = web(`var(--${token})`, mode);
      const got = ios.get(name)?.[mode] ?? [];
      expect(near(want, got), `${name} in ${mode}: iOS ${got}, web ${want}`).toBe(true);
    }
  });

  // The lock screen's widget can't read the app's: `fill` and `words` hold copies.
  it.each([
    ["fill", "ask", "tone-ask"], ["fill", "alarm", "tone-alarm"], ["fill", "live", "tone-live"], ["fill", "limit", "tone-limit"],
    ["fill", "muted", "ink-3"], ["fill", "bar", "bar-low"], ["fill", "default", "tone-ready"],
    ["words", "ask", "tone-ask-ink"], ["words", "alarm", "tone-alarm-ink"], ["words", "live", "tone-live-ink"],
    ["words", "limit", "tone-limit-ink"], ["words", "default", "tone-ready-ink"],
  ])("the lock screen's %s of %s is the web's --%s", (kind, tone, token) => {
    const body = live.split(`func ${kind}(`)[1]?.split("\n    }\n")[0] ?? "";
    const line = body.split("\n").find((text) => (tone === "default" ? /^\s*default:/ : new RegExp(`^\\s*case .*"${tone}"`)).test(text));
    const [, light = "", dark = ""] = line?.match(/\(0x(\w{6}), 0x(\w{6})\)/) ?? [];
    for (const [mode, digits] of [["light", light], ["dark", dark]] as const) {
      const want = web(`var(--${token})`, mode);
      expect(near(want, hex(digits)), `${tone} in ${mode}: the lock screen's ${digits}, web ${want}`).toBe(true);
    }
  });
});
