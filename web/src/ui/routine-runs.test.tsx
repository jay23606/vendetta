// The web client against the mock endpoint: a manager's routine team updates as one run row, and the
// unread rule (a quiet message never counts) in rows and the tab's count.
import { expect, test } from "vitest";
import { fireAlert, mock, openApp, openRow, poll, row, screen, waitFor, within } from "../test/app";

const titleCount = () => Number(/^\((\d+)\)/.exec(document.title)?.[1] ?? 0);
const NOTE = "Noted the changelog draft; nothing to relay.";

test("a manager's routine team updates fold into one run row that opens and closes", async () => {
  const { user } = await openApp("#/");
  await openRow(user, "Docs lead");
  const main = screen.getByRole("main", { name: "Docs lead" });
  const line = await within(main).findByRole("button", { name: /2 routine team updates/ });
  expect(line).toHaveAttribute("aria-expanded", "false");
  expect(within(main).queryByText(NOTE)).toBeNull();
  await user.click(line);
  expect(line).toHaveAttribute("aria-expanded", "true");
  expect(await within(main).findByText(NOTE)).toBeInTheDocument();
  await user.click(line);
  await waitFor(() => expect(within(main).queryByText(NOTE)).toBeNull());
});

test("an owner message after the run stays its own row and the run stays folded", async () => {
  const { user } = await openApp("#/");
  await openRow(user, "Docs lead");
  const main = screen.getByRole("main", { name: "Docs lead" });
  await within(main).findByRole("button", { name: /2 routine team updates/ });
  await user.click(within(main).getByRole("textbox", { name: "Message" }));
  await user.paste("Thanks, carry on");
  await user.keyboard("{Enter}");
  await waitFor(() => expect(within(main).getByText("Thanks, carry on")).toBeInTheDocument());
  expect(within(main).getByRole("button", { name: /2 routine team updates/ })).toHaveAttribute("aria-expanded", "false");
  expect(within(main).queryByText(NOTE)).toBeNull();
});

test("a muted chat's quiet message counts no unread, in its row or the tab", async () => {
  await openApp("#/");
  expect(row("Resumed audit").querySelector(".badge")).toBeNull();
  const before = titleCount();
  await mock(`/say?topic=t6&text=${encodeURIComponent("Quiet progress note")}`);
  await poll(() => 0, () => expect(row("Resumed audit")).toHaveClass("is-muted"));
  expect(row("Resumed audit").querySelector(".badge")).toBeNull();
  expect(titleCount()).toBe(before);
  // A quiet team-update reply in an unmuted manager's chat counts nothing either.
  expect(row("Docs lead").querySelector(".badge")).toBeNull();
});

test("an alert in a muted chat counts on its row, not in the tab", async () => {
  await openApp("#/");
  const before = titleCount();
  await fireAlert("t6", "Disk almost full", { sound: "alarm" });
  await waitFor(() => expect(row("Resumed audit")).toHaveClass("is-unread"));
  expect(row("Resumed audit").querySelector("a")).toHaveAttribute("aria-description", expect.stringContaining("1 unread"));
  expect(titleCount()).toBe(before);
});

test("a search hit inside a folded run opens the run and shows the hit", async () => {
  const { user } = await openApp("#/");
  await openRow(user, "Docs lead");
  const main = screen.getByRole("main", { name: "Docs lead" });
  const line = await within(main).findByRole("button", { name: /2 routine team updates/ });
  expect(within(main).queryByText(NOTE)).toBeNull();
  await user.click(within(main).getByRole("button", { name: "Search in chat" }));
  await user.type(await within(main).findByRole("textbox", { name: "Search in chat" }), "changelog draft; nothing");
  await waitFor(() => expect(line).toHaveAttribute("aria-expanded", "true"));
  expect(await within(main).findByText(NOTE)).toBeInTheDocument();
});
