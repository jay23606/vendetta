// The chat list's steady order (docs/protocol.md, List order): pinned chats lead their
// project, exited ones follow the live, and a message or a state change moves nothing.
import { type Page, expect } from "@playwright/test";
import { MOCK, open, settled, test } from "./helpers";

test.use({ viewport: { width: 1280, height: 1000 } });

/** The chat list's row titled exactly `title`. */
const row = (page: Page, title: string) => page.locator(".sidebar .row").filter({ has: page.locator(".row__title", { hasText: new RegExp(`^${title}$`) }) }).first();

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
  // Pinned from its menu, the exited chat leads its project, marked.
  await row(page, "Health check").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Pin", exact: true }).click();
  await expect(list).toHaveText(["Health check", "Fix the HUD resize", "Release notes"]);
  await expect(row(page, "Health check").locator(".row__pin")).toBeVisible();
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
  // Two live ones trade places.
  await row(page, "Release notes").dragTo(row(page, "Fix the HUD resize"));
  await expect(list).toHaveText(["Release notes", "Fix the HUD resize", "Health check"]);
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
