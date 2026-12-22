// The host's name opens the line under a chat's title and a row's last line, whole beside what is shortened after it, on a desktop and a phone, in both themes.
import { type Page, expect as strict } from "@playwright/test";
import { MOCK, online, open, settled, test } from "./helpers";

const SHOTS = process.env.HOST_NAME_SHOTS;
// A shots run records the pictures even where a check fails.
const expect = SHOTS ? strict.configure({ soft: true }) : strict;

async function world(page: Page, route: string, scheme: "dark" | "light") {
  await page.emulateMedia({ colorScheme: scheme });
  // Opens on the list: a chat's first page lays out slowly under E2E_THROTTLE, past `open`'s wait.
  await open(page);
  // The fleet names every chat's worker, so every row and header says its host.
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
    test(`the host's name is whole on its line: ${label}, ${scheme}`, async ({ page }) => {
      await page.setViewportSize({ width, height });
      await world(page, "#/topic/t1", scheme);
      const shot = async (name: string) => SHOTS && (await page.screenshot({ path: `${SHOTS}/${name}-${label}-${scheme}.png` }));
      const whole = (host: ReturnType<Page["locator"]>) => host.evaluate((el) => el.scrollWidth <= Math.ceil(el.getBoundingClientRect().width));

      // The title bar: the harness's logo, the host, then the rest, one line under the name; the bar stays two lines tall.
      const head = page.locator(".chat__head");
      const host = head.locator(".place__part.is-host");
      await expect(host).toHaveText("desk");
      expect(await whole(host)).toBe(true);
      const name = (await head.locator(".chat__name").boundingBox())!;
      const line = (await head.locator(".chat__place").boundingBox())!;
      const at = (await host.boundingBox())!;
      const logo = (await head.locator(".chat__place .provider-icon").boundingBox())!;
      expect(line.y).toBeGreaterThanOrEqual(name.y + name.height - 1);
      expect(Math.abs(logo.y + logo.height / 2 - (at.y + at.height / 2))).toBeLessThanOrEqual(2);
      expect(logo.x + logo.width).toBeLessThanOrEqual(at.x);
      expect((await head.boundingBox())!.height).toBeLessThan(80);
      await shot("chat");

      // A row says it the same way, before its branch and its team.
      await page.evaluate(() => (location.hash = "#/"));
      await settled(page);
      const rows = page.locator(".row--chat:not(.row--master)").filter({ has: page.locator(".place__part.is-host") });
      await expect(rows.first()).toBeVisible();
      for (const cut of await rows.evaluateAll((els) => els.filter((row) => { const el = row.querySelector(".place__part.is-host")!; const words = el.closest(".place__words")!.getBoundingClientRect(); return el.getBoundingClientRect().right > words.right + 0.5; }).map((row) => row.querySelector(".row__title")!.textContent)))
        expect(cut, "a row whose host is cut").toBeUndefined();
      await shot("list");
    });
  }
