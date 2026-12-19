// Voice mode with Master, opened from anywhere. Listening to replies plays real audio: e2e/narration.spec.ts.
import { expect, test } from "vitest";
import { doAction, openApp, screen, waitFor } from "../test/app";

test("talks to Master in voice mode from anywhere, and closes it", async () => {
  const { user } = await openApp("#/tasks");
  await user.keyboard("v");
  const panel = () => document.querySelector<HTMLElement>(".voice-panel");
  await waitFor(() => expect(panel()).toHaveTextContent("Master"));
  expect(panel()!.querySelector(".orb")).not.toBeNull();
  await user.click(screen.getByRole("button", { name: "End voice mode" }));
  await waitFor(() => expect(panel()).toBeNull());
  // The palette reaches it too.
  await doAction(user, "Talk to Master");
  await waitFor(() => expect(panel()).not.toBeNull());
  await user.keyboard("{Escape}");
  await waitFor(() => expect(panel()).toBeNull());
});
