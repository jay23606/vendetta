// A command an agent asked the owner to run (docs/app-protocol.md, "Secret requests"): its card
// names the method and each argument, is headed Command rather than Config, offers Allow beside
// Deny, and ends as Allowed. Layout and the other cards: e2e/secrets-cards.spec.ts.
import { expect, test } from "vitest";
import { mock, openApp, screen, waitFor, within } from "../test/app";

test("a command card shows its method and arguments, offers Allow beside Deny, and settles as Allowed", async () => {
  const { user } = await openApp("#/topic/t4");
  await mock("/secret?kind=command&topic=t4");
  const card = await screen.findByTestId("secret-card");
  expect(within(card).getByTestId("secret-title").textContent).toMatch(/asks you to confirm.*running workflow_remove/);
  expect(within(card).getByText(/Command/)).toBeTruthy();
  expect(within(card).queryByText(/Config/)).toBeNull();
  const changes = within(card).getByTestId("secret-changes").textContent ?? "";
  expect(changes).toContain("workflow_remove");
  expect(changes).toContain('"careful"');
  const buttons = within(within(card).getByRole("group", { name: "Answer" })).getAllByRole("button").map((b) => b.textContent);
  expect(buttons).toEqual(["Allow", "Deny"]);
  await user.click(within(card).getByRole("button", { name: "Allow" }));
  await waitFor(() => expect(screen.getByTestId("secret-settled").getAttribute("aria-label") ?? "").toMatch(/^Allowed/));
});
