// Settings > Match project colors on a phone: the filled Send button's glyph reads on a chat's
// project accent, which reads on the page, in light and dark. Which colour a chat takes, and the
// setting: src/ui/context-accent.test.tsx.
import { type Page, expect } from "@playwright/test";
import { open, test } from "./helpers";

test.use({ viewport: { width: 390, height: 844 } });

/** `rgb(r, g, b)` or `color(srgb r g b)` as `#rrggbb`. */
const hex = (css: string) => {
  const n = css.match(/[\d.]+/g)!.slice(0, 3).map(Number);
  const bytes = css.startsWith("color(") ? n.map((v) => Math.round(v * 255)) : n;
  return "#" + bytes.map((v) => v.toString(16).padStart(2, "0")).join("");
};
/** WCAG contrast ratio of two `#rrggbb` colours, 1 to 21. */
const contrast = (a: string, b: string) => {
  const luminance = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const [x, y] = [luminance(a), luminance(b)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
};
const context = (page: Page) => page.evaluate(() => document.documentElement.dataset.context ?? null);

for (const mode of ["light", "dark"] as const) {
  test(`Send stays readable on a project's accent in ${mode} mode`, async ({ page }) => {
    await open(page, "#/topic/t3", { appearance: JSON.stringify(mode) });
    await expect.poll(() => context(page)).not.toBeNull();
    // The filled Send button: its glyph reads on the accent, which reads on the page.
    await page.getByLabel("Message", { exact: true }).fill("Hello");
    const send = page.locator(".send-button").first();
    await expect.poll(async () => hex(await send.evaluate((el) => getComputedStyle(el).backgroundColor))).toBe(
      await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue(document.documentElement.dataset.mode === "light" ? "--ctx-light" : "--ctx-dark").trim()),
    );
    const [bg, fg] = await send.evaluate((el) => [getComputedStyle(el).backgroundColor, getComputedStyle(el).color]);
    expect(contrast(hex(bg), hex(fg))).toBeGreaterThanOrEqual(4.5);
  });
}
