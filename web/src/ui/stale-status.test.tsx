// An agent whose status went unreported (its native bridge stopped) says for how
// long, quietly, in its info window.
import { expect, test } from "vitest";
import { openAbout, openApp, row } from "../test/app";

test("a stale status says for how long in the info window", async () => {
  const { user } = await openApp("#/topic/t15");
  expect((await openAbout(user, "Error codes table")).querySelector(".about__notes .stale-for")).toHaveTextContent(/^Status stale for 3h$/);
  // Its row says nothing of it.
  expect(row("Error codes table").querySelector(".stale-for")).toBeNull();
});
