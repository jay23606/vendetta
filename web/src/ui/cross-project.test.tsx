// A member whose manager runs in another project.
// Changelog sweep runs in acme-art.shop; its manager, Docs lead, in docs-site.
import { expect, test } from "vitest";
import { go, openApp, screen, waitFor, within } from "../test/app";

/** The row titled exactly `title` within `scope`. */
const titled = (scope: HTMLElement, title: string) =>
  [...scope.querySelectorAll<HTMLElement>(".row")].filter((row) => row.querySelector(".row__title")?.textContent === title);
const group = (name: string) => screen.getByRole("region", { name });
/** The row titled `title` in a project page's Agents list. */
const pageRow = (project: string, title: string) => titled(within(screen.getByRole("main", { name: project })).getByRole("region", { name: "Agents" }), title)[0];

test("lists a member in its own project, and beneath its manager in the manager's", async () => {
  const { user } = await openApp();
  // In its own project it heads a row of its own: one line, its title alone.
  const own = titled(group("acme-art.shop"), "Changelog sweep");
  expect(own).toHaveLength(1);
  expect(own[0]).not.toHaveClass("row--member");
  expect(own[0].querySelector(".team-tag")).toBeNull();
  // Beneath its manager it stays nested.
  const nested = titled(group("docs-site"), "Changelog sweep")[0];
  expect(nested).toHaveClass("row--member");
  // Each opens the member's chat.
  await user.click(own[0].querySelector(".row__title")!);
  await waitFor(() => expect(location.hash).toBe("#/topic/t12"));
  await user.click(nested.querySelector(".row__title")!);
  await waitFor(() => expect(location.hash).toBe("#/topic/t12"));
});

test("lists the member the same way on each project's page", async () => {
  await openApp("#/project/acme-art.shop");
  await waitFor(() => expect(pageRow("acme-art.shop", "Changelog sweep")).not.toHaveClass("row--member"));
  go("#/project/docs-site");
  await screen.findByRole("main", { name: "docs-site" });
  await waitFor(() => expect(pageRow("docs-site", "Changelog sweep")).toHaveClass("row--member"));
});
