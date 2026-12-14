// A member whose manager runs in another project.
// Changelog sweep runs in acme-art.shop; its manager, Docs lead, in docs-site.
import { expect, test } from "vitest";
import { all, go, mock, openApp, screen, waitFor, within } from "../test/app";

/** The row titled exactly `title` within `scope`. */
const titled = (scope: HTMLElement, title: string) =>
  [...scope.querySelectorAll<HTMLElement>(".row")].filter((row) => row.querySelector(".row__title")?.textContent === title);
const group = (name: string) => screen.getByRole("region", { name });
const counts = (name: string) => group(name).querySelector(".project__counts");
/** The row titled `title` in a project page's Agents list. */
const pageRow = (project: string, title: string) => titled(within(screen.getByRole("main", { name: project })).getByRole("region", { name: "Agents" }), title)[0];

test("lists a cross-project member once in the sidebar, under its manager, and excludes it from its own project's list and counts", async () => {
  const { user } = await openApp();
  // Beneath its manager in docs-site, it is nested; in its own project (acme-art.shop), it is left out.
  const nested = titled(group("docs-site"), "Changelog sweep");
  expect(nested).toHaveLength(1);
  expect(nested[0]).toHaveClass("row--member");
  expect(titled(group("acme-art.shop"), "Changelog sweep")).toHaveLength(0);
  expect(titled(document.querySelector<HTMLElement>(".sidebar")!, "Changelog sweep")).toHaveLength(1);

  // Counts: acme-art.shop has Checkout copy (idle), Product photos (idle), and 1 exited history entry; Changelog sweep (idle) is counted in docs-site, not acme-art.shop.
  await waitFor(() => expect(counts("acme-art.shop")).toHaveAccessibleName("2 ready, 1 exited"));
  expect(counts("docs-site")).toHaveAccessibleName("1 running, 2 team working, 1 ready, 1 unknown");

  // Clicking the nested row opens the member's chat.
  await user.click(nested[0].querySelector(".row__title")!);
  await waitFor(() => expect(location.hash).toBe("#/topic/t12"));
});

test("lists a Chats member once in the sidebar, under its manager in another project, and excludes it from Chats' list and counts", async () => {
  const { user } = await openApp();
  await waitFor(() => expect(group("Chats")).toBeInTheDocument());
  // Add two Chats agents (no project), then assign Extra agent 1 to Fix the HUD resize (in vendetta).
  await mock("/topics?group=g-chats&n=2");
  await waitFor(() => expect(titled(group("Chats"), "Extra agent 1")).toHaveLength(1));
  await waitFor(() => expect(counts("Chats")).toHaveAccessibleName("2 ready"));

  await user.click(screen.getByRole("button", { name: "Select agents" }));
  await user.click(screen.getByRole("checkbox", { name: "Select Extra agent 1" }));
  await user.click(within(screen.getByRole("toolbar", { name: "Selected agents" })).getByRole("button", { name: "Add to Manager…" }));
  const addDialog = screen.getByRole("dialog", { name: "Add to Manager" });
  const choice = all(".project-option", addDialog).find((o) => o.querySelector(".project-option__title")?.textContent === "Fix the HUD resize")!;
  await user.click(choice);

  await waitFor(() => expect(titled(group("vendetta"), "Extra agent 1")).toHaveLength(1));
  expect(titled(group("vendetta"), "Extra agent 1")[0]).toHaveClass("row--member");
  expect(titled(group("Chats"), "Extra agent 1")).toHaveLength(0);
  expect(titled(document.querySelector<HTMLElement>(".sidebar")!, "Extra agent 1")).toHaveLength(1);

  // Chats' counts don't count the member shown under vendetta: only Extra agent 2 remains.
  await waitFor(() => expect(counts("Chats")).toHaveAccessibleName("1 ready"));
  expect(all(".row", group("Chats")).map((r) => r.querySelector(".row__title")?.textContent)).toEqual(["Extra agent 2"]);
});

test("lists the member on its own project's page, and under its manager on the manager's page", async () => {
  await openApp("#/project/acme-art.shop");
  await waitFor(() => expect(pageRow("acme-art.shop", "Changelog sweep")).not.toHaveClass("row--member"));
  go("#/project/docs-site");
  await screen.findByRole("main", { name: "docs-site" });
  await waitFor(() => expect(pageRow("docs-site", "Changelog sweep")).toHaveClass("row--member"));
});
