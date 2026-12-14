// A person's sidebar as their worker's app builds it (mock/fixtures/person-sidebar.json, from
// plugins/app's person_sidebar test): after another world was drawn and kept in this browser,
// a restarted plugin's snapshot alone decides the sections. E2E_SHOTS=DIR saves the sidebar.
import { expect } from "@playwright/test";
import { MOCK, online, open, test } from "./helpers";

test("draws a person's one Master, Chats, and the project shared with them, nothing kept from before", async ({ page }) => {
  // Another world first, which this browser keeps.
  await open(page);
  const sidebar = page.locator("nav.sidebar");
  await expect(sidebar.getByRole("region", { name: "vendetta" })).toBeVisible();
  await fetch(`${MOCK}/fixture?name=person-sidebar`);
  await page.reload();
  await online(page);
  const sections = sidebar.locator("section.group");
  await expect(sections).toHaveCount(2);
  await expect(sections.nth(0)).toHaveAttribute("aria-label", "Chats");
  await expect(sections.nth(1)).toHaveAttribute("aria-label", "atlas-sandbox · Ana");
  // One Master, above the sections; Chats holds no other.
  const rows = (within: typeof sidebar) => within.locator('a[href^="#/topic/"]');
  await expect(rows(sidebar).filter({ hasText: "Master" })).toHaveCount(1);
  await expect(rows(sections.nth(0))).toHaveCount(0);
  // The shared project with its sharer's mark, holding the starts that failed there.
  await expect(sections.nth(1)).toContainText("Ana");
  await expect(rows(sections.nth(1)).filter({ hasText: "Agent" })).toHaveCount(3);
  await expect(sidebar).not.toContainText("chats-2");
  if (process.env.E2E_SHOTS) await sidebar.screenshot({ path: `${process.env.E2E_SHOTS}/person-sidebar.png` });
});
