// A phone's project header, which needs a browser's layout. What places offer and start: src/ui/places.test.tsx.
import { expect } from "@playwright/test";
import { open, test } from "./helpers";

test.use({ viewport: { width: 390, height: 844 } });

test("a project's name stays in its header on a phone, its actions in one menu", async ({ page }) => {
  await open(page, "#/");
  await page.evaluate(() => (location.hash = "#/project/vendetta"));
  const title = page.getByRole("heading", { level: 1, name: "vendetta" });
  await expect(title).toBeVisible();
  // The whole name shows, not an ellipsis.
  await expect.poll(() => title.evaluate((el) => el.scrollWidth <= el.clientWidth && el.clientWidth > 40)).toBe(true);
  const head = page.locator(".screen__head");
  await expect(head.getByRole("button", { name: "Pin project" })).toBeVisible();
  await expect(head.getByRole("button", { name: "Project actions" })).toBeVisible();
});
