// A chat the owner snoozed or settled leaves the Overview as it leaves the list: its card waits behind a
// line that says how many are put away, the counts leave it out, and it is back when its snooze ends.
import { expect, test } from "vitest";
import { openApp, reloadApp, screen, waitFor, within } from "../test/app";

const dashEl = () => screen.getByRole("main", { name: "Overview" });
const dash = () => within(dashEl());
const card = (title: string) => dash().queryByRole("group", { name: title });
const subtitle = () => dashEl().querySelector(".screen__sub")?.textContent;
const line = (name: RegExp) => dash().queryByRole("button", { name });

/** The app as it runs now: a reload makes another. */
const app = async () => (await import("../model/store")).store;

async function openDash() {
  const opened = await openApp("#/p/dashboard/overview", { width: 1280, height: 800 });
  await waitFor(() => expect(card("Fix the HUD resize")).toBeInTheDocument());
  return opened;
}

test("a settled chat leaves its lane and the counts, and a line shows and hides it", async () => {
  const { user } = await openDash();
  await waitFor(() => expect(subtitle()).toMatch(/^3 need you/));
  expect(line(/settled|snoozed/)).toBeNull();
  await (await app()).settleAgent("t4", true);
  await waitFor(() => expect(card("Checkout copy")).toBeNull());
  await (await app()).settleAgent("t2", true);
  await waitFor(() => expect(card("Fix the HUD resize")).toBeNull());
  await waitFor(() => expect(subtitle()).toMatch(/^2 need you/));

  await user.click(line(/^Show 2 settled chats$/)!);
  await waitFor(() => expect(card("Checkout copy")).toBeInTheDocument());
  await waitFor(() => expect(line(/^Show \d/)).toBeNull());
  // A view the owner chose: nothing to clear, and kept on this device.
  expect(dash().queryByRole("group", { name: "Active filters" })).toBeNull();
  await reloadApp();
  await waitFor(() => expect(card("Fix the HUD resize")).toBeInTheDocument());
  await user.click(await dash().findByRole("button", { name: "Hide 2 settled chats" }));
  await waitFor(() => expect(card("Checkout copy")).toBeNull());

  await (await app()).settleAgent("t4", false);
  await waitFor(() => expect(card("Checkout copy")).toBeInTheDocument());
  expect(line(/^Show 1 settled chat$/)).toBeInTheDocument();
});

test("a snoozed chat's card is back when its snooze ends, without a reload", async () => {
  await openDash();
  await (await app()).snoozeAgent("t4", Date.now() + 1500);
  await waitFor(() => expect(card("Checkout copy")).toBeNull());
  expect(line(/^Show 1 snoozed chat$/)).toBeInTheDocument();
  await waitFor(() => expect(card("Checkout copy")).toBeInTheDocument(), { timeout: 5000 });
  expect(line(/snoozed/)).toBeNull();
});
