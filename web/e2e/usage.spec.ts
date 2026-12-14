// The usage plugin's Usage page in headless Chromium at desktop and phone sizes:
// navigation, provider cards & meters, shared logins, top consumers, live refresh,
// and screenshot captures under shots/.
import { mkdirSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { type Page, expect } from "@playwright/test";
import { MOCK, online, settled, test } from "./helpers";

const SHOTS_DIR = fileURLToPath(new URL("../../shots", import.meta.url));
const usage = (page: Page) => page.getByRole("main", { name: "Usage" });

async function openUsage(page: Page, desktop: boolean) {
  await fetch(`${MOCK}/reset`);
  await fetch(`${MOCK}/usage?on=1`);
  await page.goto("/");
  await page.evaluate(() => localStorage.setItem("vendetta.credentials", JSON.stringify({ server: `ws://${location.host}/v1`, token: "mock-token" })));
  await page.goto("/");
  await page.reload();
  await online(page);
  if (desktop) {
    const nav = page.locator(".sidebar .nav-item", { hasText: "Usage" });
    await expect(nav).toBeVisible();
    await expect(nav.locator(".nav-item__status")).toHaveText("84%");
    await nav.click();
  } else {
    await page.goto("/#/p/usage/usage");
    await online(page);
  }
  await expect(usage(page).getByRole("heading", { name: "Usage", level: 1 })).toBeVisible();
}

test("desktop Usage shows all providers, shared logins, top consumers, filters, and captures screenshot", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 960 });
  await openUsage(page, true);

  const main = usage(page);
  await expect(main.getByRole("region", { name: "Claude" })).toContainText("Owner · Max 20x");
  await expect(main.getByRole("region", { name: "Antigravity" })).toContainText("Gemini Models");
  await expect(main.getByRole("region", { name: "Codex" })).toContainText("Pro plan · Unlimited credits");
  await expect(main.getByRole("region", { name: "omp" })).toContainText("Claude (Max)");
  await expect(main.getByRole("region", { name: "Shared logins" })).toContainText("Ana · garden");
  await expect(main.getByRole("region", { name: "Top consumers" })).toContainText("Build usage plugin");

  await settled(page);
  if (process.env.USAGE_SHOTS) {
    mkdirSync(SHOTS_DIR, { recursive: true });
    await page.screenshot({ path: resolve(SHOTS_DIR, "usage-desktop.png") });
  }

  await main.getByRole("toolbar", { name: "Filters" }).getByRole("button", { name: "Claude Claude" }).click();
  await expect(main.getByRole("region", { name: "Antigravity" })).toHaveCount(0);
  await main.getByRole("toolbar", { name: "Filters" }).getByRole("button", { name: "Claude Claude" }).click();
  await expect(main.getByRole("region", { name: "Antigravity" })).toBeVisible();

  await main.getByRole("button", { name: "Refresh" }).click();
  await expect(page.locator(".toast")).toHaveText("Refreshing");
  await expect(main).toContainText("Updated just now");
});

test("phone Usage stacks cleanly without sideways overflow and captures screenshot", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openUsage(page, false);

  const main = usage(page);
  await expect(main.getByRole("region", { name: "Claude" })).toBeVisible();
  await expect(main.getByRole("region", { name: "Shared logins" })).toContainText("Ana · garden");
  await expect(main.getByRole("region", { name: "Top consumers" })).toContainText("Build usage plugin");

  await settled(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow).toBeLessThanOrEqual(0);

  if (process.env.USAGE_SHOTS) {
    mkdirSync(SHOTS_DIR, { recursive: true });
    await page.screenshot({ path: resolve(SHOTS_DIR, "usage-phone.png") });
  }

  await main.locator(".ui-row", { hasText: "Build usage plugin" }).click();
  await expect(page).toHaveURL(/#\/topic\/t1$/);
});
