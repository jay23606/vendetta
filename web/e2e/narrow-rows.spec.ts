// Chat rows at every sidebar width: one line, the title cut with an ellipsis before the icons at its end give way,
// the project's sandbox is left to its header, and nothing on a row is cut at its right edge.
import { type Page, expect } from "@playwright/test";
import { MOCK, open, test } from "./helpers";

const TITLES = ["Master", "Quick invoice question", "acme-web site relaunch", "acme-web pricing copy", "acme-web offer import", "Checkout form"];

async function crowded(page: Page, width: number) {
  await page.setViewportSize({ width, height: 1400 });
  await open(page);
  await fetch(`${MOCK}/crowded`);
  await expect(page.locator(".sidebar .row", { hasText: "Checkout form" })).toBeVisible({ timeout: 20_000 });
}

/** Every row titled one of `titles`: its title on one line and at least 12 characters wide, and nothing past its edges. */
async function checkRows(page: Page, titles: string[]) {
  const rows = await page.evaluate((titles) => {
    const found = [...document.querySelectorAll<HTMLElement>(".sidebar .row")].filter((row) => titles.includes(row.querySelector(".row__title")?.textContent ?? ""));
    return found.map((row) => {
      const title = row.querySelector<HTMLElement>(".row__title")!;
      const box = row.getBoundingClientRect();
      const ch = parseFloat(getComputedStyle(title).fontSize) * 0.5;
      const outside = [...row.querySelectorAll<HTMLElement>(".row__body *")]
        .filter((el) => el.getClientRects().length && getComputedStyle(el).position !== "absolute")
        .filter((el) => {
          const r = el.getBoundingClientRect();
          return r.width > 0 && (r.right > box.right + 0.5 || r.left < box.left - 0.5);
        })
        .map((el) => el.className.toString());
      const cut = [...row.querySelectorAll<HTMLElement>(".row__end, .badge:not([data-count=\"1\"])")].filter((el) => el.scrollWidth > el.clientWidth + 1).map((el) => el.className.toString());
      return {
        title: title.textContent,
        wrapped: title.getBoundingClientRect().height > parseFloat(getComputedStyle(title).lineHeight) * 1.5,
        narrow: title.getBoundingClientRect().width + 1 < Math.min(12 * ch, title.scrollWidth),
        outside,
        cut,
      };
    });
  }, titles);
  expect(rows.map((r) => r.title).sort()).toEqual([...titles].sort());
  for (const row of rows) expect(row, row.title ?? "").toMatchObject({ wrapped: false, narrow: false, outside: [], cut: [] });
  // No sideways scroll anywhere in the list.
  expect(await page.locator(".sidebar .list").first().evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
}

// The narrowest sidebar (280px), a middle one, its widest at this size, a wide screen's, and a phone's.
for (const width of [1280, 1650, 1900, 2400, 390]) {
  test(`at ${width}px, every row keeps its title on one line and nothing past its edge, in the tree`, async ({ page }) => {
    test.slow();
    await crowded(page, width);
    await checkRows(page, TITLES);
    const group = page.locator(".sidebar section.group", { has: page.locator(".project", { hasText: "acme-web-company" }) });
    // The header marks the sandbox; its rows leave it out.
    await expect(group.locator(".project .sandbox-mark")).toBeVisible();
    await expect(group.locator(".row .sandbox-mark")).toHaveCount(0);
    // The unread count of the exited manager shows whole.
    await expect(group.locator(".row", { hasText: "acme-web offer import" }).locator(".badge")).toHaveText("13");
  });
}

test("a row has its state ring, bottom-right harness chip, dimmed muted style, end host icon, and manager team strip", async ({ page }) => {
  await crowded(page, 1280);
  const nested = page.locator(".sidebar .row", { hasText: "acme-web pricing copy" });
  const link = (await nested.locator(".row__link").boundingBox())!;
  const title = (await nested.locator(".row__title").boundingBox())!;
  expect(link.height).toBeLessThanOrEqual(52);
  // State ring around the avatar, bottom-right harness chip; muted dims only the picture (no bell, normal row text/counts/host).
  await expect(nested.locator(".q-mark .q-mark__ring")).toBeVisible();
  await expect(nested.locator(".q-mark .q-mark__chip")).toBeVisible();
  await expect(nested.locator(".q-mark .q-mark__team")).toHaveCount(0);
  await expect(nested.locator(".q-mark .q-mark__state")).toHaveCount(0);
  await expect(nested.locator(".muted-mark")).toHaveCount(0);
  await expect(nested).toHaveClass(/is-muted/);
  await expect(nested.locator(".q-mark")).toHaveClass(/is-muted/);
  await expect(nested.locator(".q-mark")).not.toHaveClass(/is-dim/);
  expect(await nested.locator(".q-mark__circle").evaluate((el) => Number(getComputedStyle(el).opacity))).toBeLessThan(0.6);
  expect(await nested.locator(".row__body").evaluate((el) => Number(getComputedStyle(el).opacity))).toBe(1);
  expect(await nested.locator(".row__end .row__host").evaluate((el) => Number(getComputedStyle(el).opacity))).toBe(1);
  await expect(nested.locator(".row__end .row__host")).toBeVisible();
  await expect(nested.locator(".row__where")).toHaveCount(0);
  // Bottom-right harness chip sits inside the avatar corner without clipping past the row.
  const chip = (await nested.locator(".q-mark .q-mark__chip").boundingBox())!;
  const avatar = (await nested.locator(".q-mark").boundingBox())!;
  expect(chip.x).toBeGreaterThan(avatar.x + avatar.width * 0.45);
  expect(chip.y).toBeGreaterThan(avatar.y + avatar.height * 0.45);
  // Unread count followed by host icon sits at the line's end; manager wears a strip directly below the title area.
  const unread = page.locator(".sidebar .row", { hasText: "acme-web offer import" });
  const unreadLink = (await unread.locator(".row__link").boundingBox())!;
  const unreadTitle = (await unread.locator(".row__title").boundingBox())!;
  const end = (await unread.locator(".row__end").boundingBox())!;
  const badge = (await unread.locator(".row__end .badge").boundingBox())!;
  const host = (await unread.locator(".row__end .row__host").boundingBox())!;
  expect(Math.abs(unreadTitle.y + unreadTitle.height / 2 - (end.y + end.height / 2))).toBeLessThan(2);
  expect(end.x + end.width).toBeGreaterThan(unreadLink.x + unreadLink.width - 16);
  expect(host.x).toBeGreaterThan(badge.x + badge.width);
  const strip = unread.locator(".team-strip");
  await expect(strip).toBeVisible();
  await expect(unread.locator(".row__fold")).toHaveCount(0);
  const stripBox = (await strip.boundingBox())!;
  expect(stripBox.y).toBeGreaterThanOrEqual(unreadTitle.y + unreadTitle.height - 2);
  await strip.click();
  await expect(strip).toHaveClass(/is-collapsed/);
  const stripCounts = strip.locator(".q-counts");
  await expect(stripCounts).toBeVisible();
  const countsBox = (await stripCounts.boundingBox())!;
  expect(countsBox.x + countsBox.width).toBeGreaterThan(stripBox.x + stripBox.width - 6);
  // No last words, time, or branch.
  await expect(nested.locator(".row__subtitle, .row__time, .row__bottom")).toHaveCount(0);
});

test("collapsed projects sit tightly together without host icons, and See all opens the project page", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open(page);
  await fetch(`${MOCK}/fleet?on`);
  await fetch(`${MOCK}/on-workers`);
  await fetch(`${MOCK}/topics?group=g-mux&n=4`);
  await page.reload();
  await expect(page.locator(".link-dot.link-online").first()).toBeAttached({ timeout: 20_000 });
  // No host icons on project headers.
  await expect(page.locator(".sidebar .project .worker-mark")).toHaveCount(0);
  // See all N agents opens the project's page instead of expanding in place.
  const seeAll = page.locator('.sidebar section.group[aria-label="vendetta"] .see-all');
  await expect(seeAll).toHaveText(/^\s*See all \d+ agents$/);
  await seeAll.click();
  await expect(page).toHaveURL(/#\/project\/vendetta$/);
  const projectHead = (await page.locator(".screen--project .screen__head").boundingBox())!;
  const projectAgents = (await page.locator('.screen--project .project-group[aria-label="Agents"] h2').boundingBox())!;
  expect(projectAgents.y - (projectHead.y + projectHead.height)).toBeLessThan(120);
  // At 1280px, a project name keeps its full width before badges/labels like "toml invalid" or "stopped" shrink.
  const gardenName = page.locator('.sidebar section.group[aria-label="garden"] .project__name');
  await expect(gardenName).toBeVisible();
  expect(await gardenName.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  // Collapse two adjacent project groups by their chevrons without opening them, and verify their vertical gap is compact.
  const firstGroup = page.locator('.sidebar section.group[aria-label="peak-coach"]');
  const secondGroup = page.locator('.sidebar section.group[aria-label="groceries"]');
  const foldBox = (await firstGroup.locator(".project__fold").boundingBox())!;
  expect(foldBox.width).toBeGreaterThanOrEqual(32);
  expect(foldBox.height).toBeGreaterThanOrEqual(32);
  await firstGroup.locator(".project__fold").click();
  await secondGroup.locator(".project__fold").click();
  await expect(page).toHaveURL(/#\/project\/vendetta$/);
  const first = (await firstGroup.locator(".project").boundingBox())!;
  const second = (await secondGroup.locator(".project").boundingBox())!;
  expect(second.y - (first.y + first.height)).toBeLessThanOrEqual(8);
  // At phone widths the chevron hit area grows to at least 44x44 without shifting the project header height.
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/#/");
  await expect(page.locator(".link-dot.link-online").first()).toBeAttached({ timeout: 20_000 });
  const phoneFold = (await page.locator('.sidebar section.group[aria-label="peak-coach"] .project__fold').boundingBox())!;
  expect(phoneFold.width).toBeGreaterThanOrEqual(44);
  expect(phoneFold.height).toBeGreaterThanOrEqual(44);
  const phoneHead = (await page.locator('.sidebar section.group[aria-label="peak-coach"] .project').boundingBox())!;
  expect(phoneHead.height).toBeLessThanOrEqual(32);
});
