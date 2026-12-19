// Mark as Read reaches everything beneath what it is chosen on: a chat, a manager's team wherever it runs,
// a project as it shows, and a selection; one toast says how many chats it marked.
import { expect, test } from "vitest";
import { all, openApp, screen, sentFrames, waitFor, within, startSelecting } from "../test/app";

// docs-site: Docs lead has one unread reply; its member Changelog sweep, running in acme-art.shop, has three,
// and API reference lead's own team two more, one each.
const team = ["Docs lead", "Changelog sweep", "API reference lead", "Endpoint examples", "Error codes table"];

/** The first chat-list row titled exactly `title`. */
const titledRow = (title: string) => all(".sidebar .row").find((r) => r.querySelector(".row__title")?.textContent === title)!;
// One unread is the row's dot alone; from two its count shows (fixtures/kit/chat_row.json).
const unreadIn = (titles: string[]) =>
  titles.map((t) => {
    const row = titledRow(t);
    const count = all(".badge", row).map((b) => b.textContent).join("");
    return count || (row?.classList.contains("is-unread") ? "1" : "");
  });
const toast = () => document.querySelector(".toast");
const project = () => all(".project").find((el) => el.textContent?.includes("docs-site"))!;

test("a project's Mark as read marks every chat it shows, its manager's team elsewhere and muted chats included", async () => {
  const { user } = await openApp("#/");
  await waitFor(() => expect(unreadIn(["Docs lead", "Changelog sweep"])).toEqual(["1", "3"]));
  await user.click(within(project()).getByRole("button", { name: "Actions for docs-site" }));
  await user.click(await screen.findByRole("menuitem", { name: "Mark as read" }));
  await waitFor(() => expect(toast()).toHaveTextContent(/^Marked 5 chats as read$/));
  await waitFor(() => expect(unreadIn(team)).toEqual(["", "", "", "", ""]));
  // Nothing left to mark: the menu no longer offers it.
  await user.click(within(project()).getByRole("button", { name: "Actions for docs-site" }));
  await screen.findByRole("menuitem", { name: "Open project" });
  expect(screen.queryByRole("menuitem", { name: "Mark as read" })).toBeNull();
});

test("a manager's Mark as read marks its team at any depth, each chat once", async () => {
  const { user } = await openApp("#/");
  await user.pointer({ keys: "[MouseRight]", target: titledRow("Docs lead") });
  await user.click(await screen.findByRole("menuitem", { name: "Mark as Read" }));
  await waitFor(() => expect(toast()).toHaveTextContent(/^Marked 5 chats as read$/));
  await waitFor(() => expect(unreadIn(team)).toEqual(["", "", "", "", ""]));
});

test("a selection's Mark as Read marks each chosen chat and a chosen manager's team", async () => {
  const { user } = await openApp("#/");
  await waitFor(() => expect(unreadIn(["Checkout copy"])).toEqual(["2"]));
  await startSelecting(user);
  await user.click(screen.getByRole("checkbox", { name: "Select Checkout copy" }));
  await user.click(screen.getAllByRole("checkbox", { name: "Select API reference lead" })[0]);
  await user.click(within(screen.getByRole("toolbar", { name: "Selected agents" })).getByRole("button", { name: "Mark as Read" }));
  await waitFor(() => expect(toast()).toHaveTextContent(/^Marked 4 chats as read$/));
  expect(screen.queryByRole("toolbar", { name: "Selected agents" })).toBeNull();
  await waitFor(() => expect(unreadIn(["Checkout copy", "API reference lead", "Endpoint examples", "Error codes table", "Docs lead"])).toEqual(["", "", "", "", "1"]));
});

test("the project screen's Mark as read marks what it lists, then goes", async () => {
  const { user } = await openApp("#/project/docs-site");
  const main = () => within(screen.getByRole("main", { name: "docs-site" }));
  await user.click(await waitFor(() => main().getByRole("button", { name: "Mark as read" })));
  await waitFor(() => expect(toast()).toHaveTextContent(/^Marked 5 chats as read$/));
  await waitFor(() => expect(main().queryByRole("button", { name: "Mark as read" })).toBeNull());
});

test("a phone's project header marks its chats as read", async () => {
  const { user } = await openApp("#/", { width: 390, height: 844 });
  await user.click(within(project()).getByRole("button", { name: "Actions for docs-site" }));
  await user.click(await screen.findByRole("menuitem", { name: "Mark as read" }));
  await waitFor(() => expect(toast()).toHaveTextContent(/^Marked 5 chats as read$/));
  await waitFor(() => expect(unreadIn(team)).toEqual(["", "", "", "", ""]));
});

for (const size of [
  { name: "desktop", width: 1600, height: 1000 },
  { name: "phone", width: 390, height: 844 },
]) {
  test(`Mark all as read asks in the palette, then marks every unread chat in one request (${size.name})`, async () => {
    const { user } = await openApp("#/", size);
    const reads = sentFrames(["read"]);
    await waitFor(() => expect(unreadIn(["Docs lead", "Checkout copy"])).toEqual(["1", "2"]));
    await user.keyboard("{Control>}k{/Control}");
    await user.type(await screen.findByRole("combobox"), ">mark all");
    const option = () => within(screen.getByRole("listbox")).getByRole("option");
    await user.click(option());
    // Asked in place: nothing is marked yet.
    await waitFor(() => expect(option()).toHaveTextContent(/^Mark \d+ chats as read/));
    const count = Number(option().textContent!.match(/\d+/)![0]);
    expect(count).toBeGreaterThan(5);
    expect(unreadIn(["Docs lead", "Checkout copy"])).toEqual(["1", "2"]);
    await user.click(option());
    await waitFor(() => expect(toast()).toHaveTextContent(new RegExp(`^Marked ${count} chats as read$`)));
    await waitFor(() => expect(all(".sidebar .badge")).toHaveLength(0));
    await waitFor(() => expect(reads.length).toBe(1));
    expect(reads[0].reads).toHaveLength(count);
  });
}

test("the Mark all as read key opens the palette already asking; a second Enter marks", async () => {
  const { user } = await openApp("#/");
  const reads = sentFrames(["read"]);
  await waitFor(() => expect(unreadIn(["Checkout copy"])).toEqual(["2"]));
  await user.keyboard("{Shift>}R{/Shift}");
  const option = await waitFor(() => within(screen.getByRole("listbox")).getByRole("option", { name: /^Mark \d+ chats as read/ }));
  expect(reads).toHaveLength(0);
  await user.click(option);
  await waitFor(() => expect(reads.length).toBe(1));
});

test("the palette lists Mark all as read while a chat is unread", async () => {
  const { user } = await openApp("#/");
  await user.keyboard("{Control>}k{/Control}");
  await user.type(await screen.findByRole("combobox"), ">mark all");
  expect(within(screen.getByRole("listbox")).getByRole("option", { name: /Mark all as read/ })).toBeInTheDocument();
});
