// A phone's tab bar fits on the screen: no button of it leaves the width.
// What the tab bar and the palette hold: src/ui/command-entry.test.tsx.
import { expect } from "@playwright/test";
import { open, test } from "./helpers";

test("a phone's tab bar fits on the screen", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await open(page, "#/");
  const bar = page.locator(".tabbar");
  await expect(bar.getByRole("button", { name: "New agent" })).toBeVisible();
  for (const box of await bar.locator("button").evaluateAll((els) => els.map((el) => el.getBoundingClientRect().right))) expect(box).toBeLessThanOrEqual(390);
});
