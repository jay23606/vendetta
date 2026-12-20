// Row size (Settings → Appearance) as laid out: Compact rows and project heads are shorter than
// Regular's, Large's taller, and a compact row under a finger still keeps 44 px. The setting and
// its keeping: src/ui/composer-settings.test.tsx. ROW_SIZE_SHOTS=DIR keeps a picture of each.
import { type Page, expect } from "@playwright/test";
import { open, settled, test } from "./helpers";

const SIZES = ["compact", "regular", "large"] as const;

/** The first top-level chat row's height and the first project head's, in the sidebar. */
async function heights(page: Page) {
  const sidebar = page.getByRole("navigation", { name: "Chats" });
  await expect(sidebar.locator(".row--chat:not(.row--member):not(.row--master)").first()).toBeVisible();
  await settled(page);
  return sidebar.evaluate((nav) => ({
    row: nav.querySelector(".row--chat:not(.row--member):not(.row--master) .row__link")!.getBoundingClientRect().height,
    project: nav.querySelector(".project")!.getBoundingClientRect().height,
  }));
}

test("compact rows are shorter and large rows taller than regular ones", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const seen: Record<string, { row: number; project: number }> = {};
  for (const size of SIZES) {
    await open(page, "#/", { rowSize: JSON.stringify(size) });
    seen[size] = await heights(page);
    if (process.env.ROW_SIZE_SHOTS) await page.screenshot({ path: `${process.env.ROW_SIZE_SHOTS}/web-${size}.png` });
  }
  expect(seen.compact.row).toBeLessThan(seen.regular.row - 6);
  expect(seen.large.row).toBeGreaterThan(seen.regular.row + 6);
  expect(seen.compact.project).toBeLessThan(seen.regular.project);
  expect(seen.large.project).toBeGreaterThan(seen.regular.project);
});

test.describe("touch", () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });
  test("a compact row keeps a 44 px target", async ({ page, browserName }) => {
    test.skip(browserName !== "chromium", "isMobile is Chromium's");
    await open(page, "#/", { rowSize: JSON.stringify("compact") });
    expect((await heights(page)).row).toBeGreaterThanOrEqual(44);
  });
});
