// The web shows the chat list in the server's order (docs/app-protocol.md, Chat list), never its own:
// home, a project's page, and a manual reorder, which shows at once and stays once the server's list comes.
import { expect, test } from "vitest";
import { all, go, mock, openApp, screen, waitFor, within } from "../test/app";

const sidebar = () => document.querySelector<HTMLElement>(".sidebar")!;
const rowsOf = (scope: ParentNode) => all(".row", scope).map((r) => `${r.classList.contains("row--member") ? "  " : ""}${r.querySelector(".row__title")?.textContent}`);
const sectionsOf = () => all("section.group", sidebar()).map((s) => s.getAttribute("aria-label"));
const vendetta = () => within(sidebar()).getByRole("region", { name: "vendetta" });

const row = (topic: string, depth = 0, band = "live") => ({ topic, depth, band });
/**
 * An order no client sort would make: docs-site above Chats and vendetta; in vendetta the exited
 * Health check above the live chats, the oldest chat (Release notes) above the newer manager, and
 * the manager's members newest last.
 */
const LIST = {
  master: "master",
  sections: [
    { id: "g-docs", title: "docs-site", rows: [row("t15"), row("t11"), row("t13", 1), row("t14", 2)] },
    { id: "g-chats", title: "Chats", rows: [] },
    { id: "g-mux", title: "vendetta", rows: [row("t8", 0, "exited"), row("t3"), row("t2"), row("t1", 1), row("t6", 1)] },
  ],
};
const VENDETTA = ["Health check", "Release notes", "Fix the HUD resize", "  Web client parity", "  Resumed audit"];

test("home and a project's page show the server's list as given", async () => {
  await openApp();
  await waitFor(() => expect(sectionsOf()).toContain("vendetta"));
  await mock(`/list?set=${encodeURIComponent(JSON.stringify(LIST))}`);
  await waitFor(() => expect(sectionsOf()).toEqual(["docs-site", "Chats", "vendetta"]));
  // The sidebar lists what needs you first in each project; the rest as the server gave it.
  expect(rowsOf(vendetta())).toEqual([...VENDETTA.slice(1), VENDETTA[0]]);
  expect(rowsOf(within(sidebar()).getByRole("region", { name: "docs-site" }))).toEqual(["Error codes table", "Docs lead", "  API reference lead", "  Endpoint examples"]);
  // A project's page lists its section the same way.
  go("#/project/vendetta");
  const page = await screen.findByRole("main", { name: "vendetta" });
  await waitFor(() => expect(rowsOf(within(page).getByRole("region", { name: "Agents" }))).toEqual(VENDETTA));
  // The server's next list moves them again.
  await mock("/list?computed");
  await waitFor(() => expect(sectionsOf().slice(0, 1)).toEqual(["Chats"]));
});

test("a manual reorder shows at once, and stays once the server's list and reply come", async () => {
  const { store } = await openApp();
  const tops = () => all(".row:not(.row--member)", vendetta()).map((r) => r.querySelector(".row__title")?.textContent);
  await waitFor(() => expect(tops().length).toBeGreaterThanOrEqual(2));
  const listed = (JSON.parse(await mock("/list")) as typeof LIST).sections.find((s) => s.id === "g-mux")!.rows;
  const ids = listed.filter((r) => r.depth === 0 && r.band === "live").map((r) => r.topic);
  const [first, second, ...rest] = tops();
  // The drag's siblings, the second first (the drag itself: declutter.test.tsx).
  let replied = false;
  const reply = store.reorderAgents([ids[1], ids[0], ...ids.slice(2)]).then((ok) => ((replied = true), ok));
  await waitFor(() => expect(tops()).toEqual([second, first, ...rest]));
  expect(replied).toBe(false);
  expect(await reply).toBe(true);
  // The server's list, which came before the reply, has it so: nothing moves back.
  expect(tops()).toEqual([second, first, ...rest]);
});
