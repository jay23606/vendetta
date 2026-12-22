// The inspector's Changes tab: the changes the chat's agent opened and, for a
// manager, its team's, each with its state and line counts, opening the change
// in place on a click; the tab is the default while there are changes.
import { expect, test } from "vitest";
import { go, openApp, screen, waitFor, within } from "../test/app";

const inspector = () => within(screen.getByRole("complementary", { name: /^Details of / }));
const changes = () => inspector().queryByRole("tabpanel");
const titles = () => [...(changes()?.querySelectorAll(".ui-row__title") ?? [])].map((el) => el.textContent);
const rowOf = (title: string) => within(changes()!).getAllByRole("button").find((el) => el.textContent?.includes(title))!;

test("an agent's change opens beside its chat on the default Changes tab, with the plugin's own page", async () => {
  await openApp("#/topic/t1");
  // Its own, not one it no longer shows (the mock's hidden change); a lone change opens at once.
  await waitFor(() => expect(inspector().getByRole("tab", { name: /^Changes/ })).toHaveAttribute("aria-selected", "true"));
  await waitFor(() => expect(within(changes()!).getByText("Reconnect the app link with backoff")).toBeInTheDocument());
});

test("a manager's inspector lists its own changes and its team's, and follows the chat shown", async () => {
  await openApp("#/topic/t2");
  await waitFor(() => expect(titles()).toEqual(["Keep the HUD card on screen after a resize", "Reconnect the app link with backoff"]));
  const row = rowOf("Reconnect the app link with backoff");
  expect(row).toHaveTextContent("Open");
  expect(within(row).getByLabelText(/^\d+ added, \d+ removed$/)).toBeInTheDocument();
  // A lead with none of its own: its members', at their states.
  go("#/topic/t16");
  await waitFor(() => expect(titles()).toEqual(["Invoice totals in minor units", "Ledger test fixtures from one builder"]));
  expect(rowOf("Invoice totals in minor units")).toHaveTextContent("Closed");
  go("#/topic/t4");
  // A lone change opens in place.
  await waitFor(() => expect(within(changes()!).getAllByText("Shorter shipping note at checkout").length).toBeGreaterThan(0));
  // No changes: the tab says so, and another opens.
  go("#/topic/t6");
  await waitFor(() => expect(screen.getByRole("complementary", { name: "Details of Resumed audit" })).toBeInTheDocument());
  expect(titles()).toEqual([]);
  expect(inspector().getByRole("tab", { name: "Usage" })).toHaveAttribute("aria-selected", "true");
});
