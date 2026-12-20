// The host mark (`>_` for a Linux worker) sits beside the age in the Master row and on the header's own line in a chat, on a desktop and a phone, in both themes.
import { type Page, expect as strict } from "@playwright/test";
import { MOCK, online, open, settled, test } from "./helpers";

const SHOTS = process.env.TERMINAL_MARK_SHOTS;
// A shots run records the pictures even where a check fails.
const expect = SHOTS ? strict.configure({ soft: true }) : strict;

async function world(page: Page, route: string, scheme: "dark" | "light") {
  await page.emulateMedia({ colorScheme: scheme });
  // Opens on the list: a chat's first page lays out slowly under E2E_THROTTLE, past `open`'s wait.
  await open(page);
  // The fleet names every chat's worker, so every row and header draws its host mark.
  await fetch(`${MOCK}/fleet?on`);
  await fetch(`${MOCK}/on-workers`);
  await page.reload();
  await online(page);
  await page.evaluate((hash) => (location.hash = hash), route);
  await expect(page.locator(".chat__scroll[data-growing]")).toHaveCount(0, { timeout: 30_000 });
  await settled(page);
}

for (const scheme of ["dark", "light"] as const)
  for (const [label, width, height] of [["desktop", 1280, 900], ["phone", 390, 844]] as const) {
    test(`the host mark sits on its line: ${label}, ${scheme}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await world(page, "#/topic/t1", scheme);
      const shot = async (name: string) => SHOTS && (await page.screenshot({ path: `${SHOTS}/${name}-${label}-${scheme}.png` }));

      // The chat header: the mark sits on the status line, beside its words, and the header stays one line tall.
      const head = page.locator(".chat__head");
      const mark = head.locator(".row__host");
      await expect(mark).toBeVisible();
      const m = (await mark.boundingBox())!;
      const view = (await head.locator(".chat__title p").boundingBox())!;
      expect(Math.abs(m.y + m.height / 2 - (view.y + view.height / 2))).toBeLessThanOrEqual(2);
      const h = (await head.boundingBox())!;
      expect(h.height).toBeLessThan(80);
      await shot("chat");

      // Master's row (the sidebar on a desktop, the list on a phone): the mark is beside the age.
      await page.evaluate(() => (location.hash = "#/"));
      await settled(page);
      const row = page.locator(".row--master").first();
      await expect(row.locator(".row__host")).toBeVisible();
      await expect(row.locator(".row__time")).toBeVisible();
      const hm = (await row.locator(".row__host").boundingBox())!;
      const tm = (await row.locator(".row__time").boundingBox())!;
      expect(tm.x - (hm.x + hm.width)).toBeLessThanOrEqual(12);
      expect(Math.abs(hm.y + hm.height / 2 - (tm.y + tm.height / 2))).toBeLessThanOrEqual(2);
      await shot("master");

      // An ordinary row draws it the same way.
      const chat = page.locator(".row--chat:not(.row--master)").filter({ has: page.locator(".row__host") }).filter({ has: page.locator(".row__time") }).first();
      await expect(chat.locator(".row__host")).toBeVisible();
      await expect(chat.locator(".row__time")).toBeVisible();
      const ch = (await chat.locator(".row__host").boundingBox())!;
      const ct = (await chat.locator(".row__time").boundingBox())!;
      expect(ct.x - (ch.x + ch.width)).toBeLessThanOrEqual(12);
      expect(Math.abs(ch.y + ch.height / 2 - (ct.y + ct.height / 2))).toBeLessThanOrEqual(2);

      // A manager whose team works has no state word: the line opens on the mark, with no middot before the project.
      await fetch(`${MOCK}/state?topic=t2&state=idle`);
      await page.evaluate(() => (location.hash = "#/topic/t2"));
      await settled(page);
      const line = page.locator(".chat__head .chat__title p");
      await expect(line.locator(".chat__state")).toHaveCount(0);
      await expect(line.locator(".row__host")).toBeVisible();
      if (width > 600) {
        const project = line.locator(".chat__project");
        await expect(project).toBeVisible();
        expect(await project.evaluate((el) => getComputedStyle(el, "::before").content)).toBe("none");
      }

      // Project page and home.
      await page.evaluate(() => (location.hash = "#/project/vendetta"));
      await settled(page);
      await shot("project");
      await page.evaluate(() => (location.hash = "#/home"));
      await settled(page);
      await shot("home");
    });
  }
