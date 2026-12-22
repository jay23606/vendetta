// Where each chat runs (#381): on a coordinator's fleet every chat names its worker, its own
// endpoint's too, and a sandbox's chat its sandbox; a row and the header say
// it in words, before the project, and search finds a chat by it. Two projects
// of one name, one on each worker, fold apart (docs/app-protocol.md, "Workers").
import { expect, test } from "vitest";
import { all, mock, openApp, reloadApp, row, screen, waitFor, within } from "../test/app";

const rows = (title: string) => all(".sidebar .row").filter((el) => el.querySelector(".row__title")?.textContent === title);

test("off a coordinator a host's chat names no place, a sandbox's its sandbox", async () => {
  await openApp();
  expect(all(".sidebar .place__part.is-host")).toHaveLength(0);
  expect(row("Product photos").querySelector(".place__part.is-sandbox")).toBeNull();
  expect(row("Pantry sync").querySelector(".row__place")).toHaveTextContent(/^groceries$/);
});

test("on a fleet every chat names where it runs, search finds it by that, and same-named projects fold apart", async () => {
  const { user } = await openApp("#/", { before: () => mock("/on-workers") });
  // Every row names its worker: vm's chat vm, the rest desk.
  const place = (title: string) => row(title).querySelector(".row__place");
  await waitFor(() => expect(place("Checkout copy")).toHaveTextContent(/^vm$/));
  expect(place("Product photos")).toHaveTextContent(/^desk$/);
  expect(place("Pantry sync")).toHaveTextContent(/^desk · groceries$/);
  expect(place("Pantry sync")).toHaveAttribute("title", "desk · sandbox groceries");
  // Search finds a chat by where it runs.
  await user.keyboard("{Control>}k{/Control}");
  const search = await screen.findByRole("dialog", { name: "Search" });
  await user.keyboard("vm");
  await within(search).findByText("Checkout copy");
  await user.keyboard("{Escape}");
  // Two acme-art.shop projects: one on vm, one on desk; a project's header names no host.
  const shops = screen.getAllByRole("region", { name: "acme-art.shop" }).filter((el) => el.closest(".sidebar"));
  expect(shops).toHaveLength(2);
  for (const shop of shops) expect(shop.querySelector(".project")).not.toHaveTextContent(/\b(vm|desk)\b/);
  const on = (title: string) => shops.find((shop) => within(shop).queryByText(title));
  expect(on("Checkout copy")).toBeTruthy();
  const here = on("Product photos")!;
  expect(here).toBeTruthy();
  // Folding one leaves the other open, after a reload too.
  await user.click(within(here).getByRole("button", { name: "Hide acme-art.shop's agents", expanded: true }));
  await waitFor(() => expect(rows("Product photos")).toHaveLength(0));
  expect(rows("Checkout copy").length).toBeGreaterThan(0);
  await reloadApp();
  await waitFor(() => expect(rows("Checkout copy").length).toBeGreaterThan(0));
  expect(rows("Product photos")).toHaveLength(0);
  // Its chat says it under its name.
  await user.click(rows("Checkout copy")[0].querySelector<HTMLElement>(".row__link")!);
  await waitFor(() => expect(document.querySelector(".chat__head .chat__place")).toHaveTextContent(/^vm · acme-art\.shop$/));
});
