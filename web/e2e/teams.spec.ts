// The web client against the mock endpoint: managers and their teams, where only a browser's layout
// shows it: whether a name fits beside its tag, how tags look, and where a press on a member tag lands.
// The rest: src/ui/teams.test.tsx.
import { type Page, expect } from "@playwright/test";
import { MOCK, open, test } from "./helpers";

/** Opens the search from the chat list's box and types into it. */
async function searchFor(page: Page, text: string) {
  await page.getByLabel("Search chats").click();
  await page.getByRole("dialog", { name: "Search" }).getByRole("combobox").fill(text);
}

/** A chat the search found, by its exact title. */
const found = (page: Page, title: string) => page.getByRole("dialog", { name: "Search" }).getByRole("option").filter({ has: page.locator(".switcher__title", { hasText: new RegExp(`^${title}$`) }) });

test("a manager's name keeps its row's first line at 1280 wide, its avatar's state ring and team strip below it", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open(page);
  await fetch(`${MOCK}/retitle?topic=t2&title=${encodeURIComponent("Review team agents")}`);
  const manager = page.locator(".sidebar .row").filter({ has: page.locator(".row__title", { hasText: /^Review team agents$/ }) });
  await expect(manager.locator(".chat-mark .q-mark__ring")).toBeVisible();
  await expect(manager.locator(".q-mark__team")).toHaveCount(0);
  await expect(manager.locator(".team-tag--manager")).toHaveCount(0);
  // No right-side collapse button; instead a thin strip directly below the title area.
  await expect(manager.locator(".row__fold")).toHaveCount(0);
  await expect(manager.locator(".team-strip")).toBeVisible();
  const title = await manager.locator(".row__title").evaluate((el) => ({ height: el.getBoundingClientRect().height, line: parseFloat(getComputedStyle(el).lineHeight), overflow: getComputedStyle(el).textOverflow }));
  expect(title.height).toBeLessThan(title.line * 1.5);
  expect(title.overflow).toBe("ellipsis");
  // The search shows a member's manager by name.
  await searchFor(page, "parity");
  await expect(found(page, "Web client parity").locator(".team-tag--member")).toContainText("Review team agents");
});

test("a chat header keeps a member's tag beside a name that fits, and moves it beneath one that does not", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open(page, "#/topic/t1");
  const head = page.locator(".chat__head");
  await expect(head.locator(".chat__name .team-tag--member")).toContainText("Fix the HUD resize");
  await fetch(`${MOCK}/retitle?topic=t1&title=${encodeURIComponent("Port the web client to every screen the app has, ".repeat(4).trim())}`);
  await expect(head.locator("p .team-tag--member")).toContainText("Fix the HUD resize");
  await expect(head.locator(".chat__name .team-tag")).toHaveCount(0);
  await fetch(`${MOCK}/retitle?topic=t1&title=Parity`);
  await expect(head.locator(".chat__name .team-tag--member")).toContainText("Fix the HUD resize");
});

test("a manager's chat header draws its row's avatar, state ring and all, and its muted bell at the title line's end", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open(page, "#/topic/t13");
  const head = page.locator(".chat__head");
  await expect(head.locator(".chat-mark .q-mark__ring")).toBeVisible();
  await expect(head.locator(".chat-mark.is-muted")).toBeVisible();
  await expect(head.locator(".team-tag--manager")).toHaveCount(0);
  // Manager header subtitle keeps state word (or team counts for managers), dropping duplicate icons.
  await expect(head.locator("p > .state-dot")).toHaveCount(0);
  await expect(head.locator("p .provider-icon")).toHaveCount(0);
  await expect(head.locator("p .q-counts")).toBeVisible();
  // The bell sits at the line's end, right of the name and its tag.
  const bell = head.locator(".chat__name .muted-mark");
  await expect(bell).toBeVisible();
  const [name, tag, line] = await Promise.all([head.locator("h1").boundingBox(), head.locator(".chat__name .team-tag").boundingBox(), head.locator(".chat__name").boundingBox()]);
  const at = (await bell.boundingBox())!;
  expect(at.x).toBeGreaterThan(Math.max(name!.x + name!.width, tag!.x + tag!.width));
  expect(Math.abs(at.x + at.width - (line!.x + line!.width))).toBeLessThan(1);
});

test("tags that are no buttons look like none: a project file's states are plain labels", async ({ page }) => {
  await open(page, "#/");
  const plain = async (selector: string) => {
    const el = page.locator(selector).first();
    await expect(el).toBeVisible();
    const style = await el.evaluate((e) => {
      const s = getComputedStyle(e);
      return { shadow: s.boxShadow, border: s.borderTopStyle === "none" || s.borderTopWidth === "0px", background: s.backgroundColor };
    });
    expect(style, selector).toEqual({ shadow: "none", border: true, background: "rgba(0, 0, 0, 0)" });
  };
  await page.evaluate(() => (location.hash = "#/project/billing"));
  await plain(".project-file__state");
});

// A member's manager on its row's details line opens the manager's chat only where it is drawn:
// a press just past its last letter, just below it, or on the dot before it opens the row's own.
for (const touch of [false, true]) {
  test.describe(touch ? "on a touch screen" : "with a mouse", () => {
    if (touch) test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

    test("History: the member tag's drawn glyph and names open its manager, nothing around them", async ({ page }) => {
      const press = async (x: number, y: number) => (touch ? page.touchscreen.tap(x, y) : page.mouse.click(x, y));
      const history = (title: string) => page.locator(".row--history").filter({ has: page.locator(".row__title", { hasText: new RegExp(`^${title}$`) }) });
      const cases: [string, (names: DOMRect, tag: DOMRect) => [number, number], RegExp][] = [
        ["just past its last letter", (n) => [n.right + 3, n.top + n.height / 2], /#\/topic\/t1$/],
        ["just below it", (n) => [n.left + n.width / 2, n.bottom + 3], /#\/topic\/t1$/],
        ["on the dot before it", (_, t) => [t.left + 3, t.top + t.height / 2], /#\/topic\/t1$/],
        ["on its names", (n) => [n.left + n.width / 2, n.top + n.height / 2], /#\/topic\/t2$/],
        ["on its glyph", (n, t) => [t.left + (n.left - t.left) - 6, n.top + n.height / 2], /#\/topic\/t2$/],
      ];
      for (const [place, at, opens] of cases) {
        await open(page, "#/");
        await page.getByRole("radio", { name: "History" }).click();
        const tag = history("Web client parity").locator(".team-tag--member");
        await expect(tag).toBeVisible();
        const names = (await tag.locator(".team-tag__names").evaluate((el) => el.getBoundingClientRect().toJSON())) as DOMRect;
        const box = (await tag.evaluate((el) => el.getBoundingClientRect().toJSON())) as DOMRect;
        const [x, y] = at(names, box);
        await press(x, y);
        await expect(page, `a press ${place}`).toHaveURL(opens);
      }
    });
  });
}
