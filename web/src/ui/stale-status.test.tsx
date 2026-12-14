// An agent whose status went unreported (its native bridge stopped) says for how
// long, quietly, in its chat's header.
import { expect, test } from "vitest";
import { openApp, row, screen, waitFor } from "../test/app";

test("a stale status says for how long in the header", async () => {
  await openApp("#/topic/t15");
  await waitFor(() => expect(screen.getByRole("main", { name: "Error codes table" }).querySelector(".chat__stale")).toHaveTextContent(/^Status stale for 3h$/));
  // Its one-line row says nothing of it.
  expect(row("Error codes table").querySelector(".stale-for")).toBeNull();
});
