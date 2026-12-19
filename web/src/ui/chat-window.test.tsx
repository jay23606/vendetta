// A chat's window: it holds the newest rows, and Show earlier brings the older ones.
import { expect, test } from "vitest";
import { mock, openApp, screen, waitFor, within } from "../test/app";

/** The Checkout copy chat with 60 in-between responses after its few messages. */
async function withSteps() {
  const app = await openApp("#/topic/t4", { before: () => mock("/steps?topic=t4&n=60") });
  return { ...app, chat: within(screen.getByRole("main", { name: "Checkout copy" })) };
}

test("the newest 60 rows show, and Show earlier brings the older ones that exist", async () => {
  const { chat, user } = await withSteps();
  const earlier = await chat.findByRole("button", { name: "Show earlier messages" });
  expect(chat.queryByText("Make the checkout copy shorter and friendlier.")).toBeNull();
  await user.click(earlier);
  await chat.findByText("Make the checkout copy shorter and friendlier.");
  await waitFor(() => expect(chat.queryByRole("button", { name: "Show earlier messages" })).toBeNull());
});
