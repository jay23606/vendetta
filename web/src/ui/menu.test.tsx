// A menu entry that opens a submenu shows a chevron, never a plus sign.
import { expect, test } from "vitest";
import { openApp, row, screen, waitFor } from "../test/app";

test("a submenu entry shows a chevron that turns down once it is open", async () => {
  const { user } = await openApp("#/");
  await user.pointer({ keys: "[MouseRight]", target: row("Checkout copy") });
  const entry = await screen.findByRole("menuitem", { name: /Snooze…/ });
  const mark = entry.querySelector(".menu__more")!;
  expect(mark.textContent).toBe("");
  expect(mark.querySelector("svg.lucide-chevron-right")).not.toBeNull();
  await user.click(entry);
  await waitFor(() => expect(entry.querySelector(".menu__more svg.lucide-chevron-down")).not.toBeNull());
});
