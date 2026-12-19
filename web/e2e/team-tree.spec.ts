// How a nested team tree's disclosure sits on a narrow desktop, which needs a browser's layout.
// The Overview's Show muted toggle, team trees, and Team working: src/ui/team-tree.test.tsx.
import { type Page, expect } from "@playwright/test";
import { open, test } from "./helpers";

const dash = (page: Page) => page.getByRole("main", { name: "Overview" });
const mutedToggle = (page: Page) => dash(page).getByRole("radiogroup", { name: "Hide muted or Show muted" });
const disclosure = (page: Page, title: string) => dash(page).getByRole("button", { name: new RegExp(`^Team of ${title}: `) });

test.describe("narrow desktop", () => {
  test.use({ viewport: { width: 1024, height: 800 } });

  test("a nested tree's disclosure keeps one line beside its chevron", async ({ page }) => {
    await open(page, "#/p/dashboard/overview");
    await mutedToggle(page).getByRole("radio", { name: "Show muted" }).click();
    await disclosure(page, "Docs lead").click();
    const sub = dash(page).getByRole("group", { name: "Team of Docs lead" }).getByRole("button", { name: /^Team of API reference lead: / });
    await expect(sub).toHaveAccessibleName("Team of API reference lead: 2 members · 1 working");
    const box = (await sub.boundingBox())!;
    const chevron = (await sub.locator(".dash-tree__chevron").boundingBox())!;
    expect(box.height).toBeLessThan(30);
    expect(chevron.x - box.x).toBeLessThan(10);
  });
});
