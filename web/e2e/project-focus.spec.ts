import { expect, test } from "@playwright/test";
import { open } from "./helpers";

test("the project tree follows the open chat and its chevron folds the focused project", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open(page, "#/topic/t4", { followProjects: "true" });
  const shop = page.locator('.sidebar section.group[aria-label="acme-art.shop"]');
  await expect(shop.locator(".row").first()).toBeVisible();
  await expect(page.locator('.sidebar section.group[aria-label="vendetta"] .row')).toHaveCount(0);
  const fold = shop.locator(".project__fold");
  const box = (await fold.boundingBox())!;
  expect(box.width).toBeGreaterThanOrEqual(24);
  expect(box.height).toBeGreaterThanOrEqual(24);
  await fold.hover();
  await expect(fold).toHaveAttribute("title", /^Hide /);
  await fold.click();
  await expect(shop.locator(".row")).toHaveCount(0);
  await expect(page).toHaveURL(/#\/topic\/t4$/);
});
