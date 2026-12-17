// The chat list's steady order (docs/protocol.md, List order): pinned chats lead their
// project, exited ones follow the live, and a message or a state change moves nothing.
import { type Locator, type Page, expect } from "@playwright/test";
import { MOCK, open, settled, test } from "./helpers";

test.use({ viewport: { width: 1280, height: 1000 } });

/** The chat list's row titled exactly `title`. */
const row = (page: Page, title: string) => page.locator(".sidebar .row").filter({ has: page.locator(".row__title", { hasText: new RegExp(`^${title}$`) }) }).first();

/**
 * Drags `source` onto `target`'s top or bottom half by hand: the list folds and shrinks once a drag
 * starts, so the target is found where it settles.
 */
async function drag(page: Page, source: Locator, target: Locator, half: "top" | "bottom") {
  await source.hover();
  await page.mouse.down();
  const at = (await source.boundingBox())!;
  await page.mouse.move(at.x + 40, at.y + 2, { steps: 3 });
  await expect(page.locator("html")).toHaveClass(/is-dragging-row/);
  // The rows glide to their shorter places first.
  await settled(page);
  const box = (await target.boundingBox())!;
  await page.mouse.move(box.x + 40, half === "top" ? box.y + 2 : box.y + box.height - 2, { steps: 4 });
  await page.mouse.up();
}

/** The titles of a project's top-level rows, top to bottom. */
const tops = (page: Page, project: string) => page.locator(`.sidebar section[aria-label="${project}"] .row:not([data-depth]) .row__title`);

test("a message or a state change moves no row; a pinned chat leads, an exited one follows the live", async ({ page }) => {
  await open(page);
  const list = tops(page, "vendetta");
  await expect(list).toHaveText(["Fix the HUD resize", "Release notes", "Health check"]);
  // The older chat hears back and its approval ends: it stays where it is.
  const notes = row(page, "Release notes");
  await fetch(`${MOCK}/say?topic=t3&text=${encodeURIComponent("Drafted the notes.")}`);
  await expect(notes.locator(".badge")).toHaveAttribute("data-count", "6");
  await fetch(`${MOCK}/state?topic=t3&state=running`);
  await expect(notes).not.toContainText("Approval required");
  await settled(page);
  await expect(list).toHaveText(["Fix the HUD resize", "Release notes", "Health check"]);
  // Pinned from its menu, the exited chat leads its project.
  await row(page, "Health check").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Pin", exact: true }).click();
  await expect(list).toHaveText(["Health check", "Fix the HUD resize", "Release notes"]);
  // An agent that exits goes below the live ones; a pinned one stays first.
  await fetch(`${MOCK}/exit?topic=t2`);
  await expect(list).toHaveText(["Health check", "Release notes", "Fix the HUD resize"]);
  // Every device keeps the same pins: the worker has it.
  expect((await (await fetch(`${MOCK}/pinned`)).json()).agents).toEqual(["t8"]);
});

test("a dragged chat moves only among its own group", async ({ page }) => {
  await open(page);
  const list = tops(page, "vendetta");
  await expect(list).toHaveText(["Fix the HUD resize", "Release notes", "Health check"]);
  // An exited chat dropped among the live ones stays with the exited.
  await row(page, "Health check").dragTo(row(page, "Fix the HUD resize"));
  await settled(page);
  await expect(list).toHaveText(["Fix the HUD resize", "Release notes", "Health check"]);
  // Two live ones trade places: dropped on its top half, it goes before.
  await drag(page, row(page, "Release notes"), row(page, "Fix the HUD resize"), "top");
  await expect(list).toHaveText(["Release notes", "Fix the HUD resize", "Health check"]);
});

test("a dragged manager's team folds and every row shows only its picture and title until the drop", async ({ page }) => {
  await open(page);
  const list = tops(page, "vendetta");
  const member = page.locator('.sidebar section[aria-label="vendetta"] .row[data-depth]', { hasText: "Web client parity" });
  await expect(list).toHaveText(["Fix the HUD resize", "Release notes", "Health check"]);
  await expect(member).toBeVisible();
  const notes = row(page, "Release notes");
  const tall = (await notes.boundingBox())!.height;
  // Held: its members go, and every row is shorter, with nothing at its end.
  // Picked up within its row, as `drag` does, once the list has settled where it is.
  const manager = row(page, "Fix the HUD resize");
  await settled(page);
  await manager.hover();
  await page.mouse.down();
  const at = (await manager.boundingBox())!;
  await page.mouse.move(at.x + 40, at.y + 2, { steps: 3 });
  await expect(page.locator("html")).toHaveClass(/is-dragging-row/);
  await page.mouse.move(60, (await notes.boundingBox())!.y, { steps: 4 });
  await expect(member).toHaveCount(0);
  await expect.poll(async () => (await notes.boundingBox())!.height).toBeLessThan(tall - 4);
  await expect(notes.locator(".row__end")).toBeHidden();
  // Dropped on the bottom half of its peer, once the rows have glided there, it goes after it, and its team is back.
  await settled(page);
  const box = (await notes.boundingBox())!;
  await page.mouse.move(box.x + 60, box.y + box.height - 2, { steps: 4 });
  await page.mouse.up();
  await expect(list).toHaveText(["Release notes", "Fix the HUD resize", "Health check"]);
  await expect(member).toBeVisible();
  await expect(page.locator("html")).not.toHaveClass(/is-dragging-row/);
  expect((await notes.boundingBox())!.height).toBeCloseTo(tall, 0);
});

test("a refused pin goes back and says why", async ({ page }) => {
  await open(page);
  await fetch(`${MOCK}/delay?request=agents.pin&ms=600`);
  await fetch(`${MOCK}/fail?request=agents.pin&message=${encodeURIComponent("At most 256 agents are pinned; unpin one first")}`);
  const list = tops(page, "vendetta");
  await row(page, "Health check").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Pin", exact: true }).click();
  // At once, before the worker answers.
  await expect(list.first()).toHaveText("Health check");
  await expect(page.getByText("At most 256 agents are pinned; unpin one first")).toBeVisible();
  await expect(list).toHaveText(["Fix the HUD resize", "Release notes", "Health check"]);
});
