// The words on a card and the button under them are one request's: once a card's request gave way to another, its
// answers hold still a moment, and a key held down answers nothing.
import { fireEvent, render } from "@testing-library/react";
import { expect, test } from "vitest";
import { all, mock, openApp, poll, screen, sentFrames, waitFor, within } from "../test/app";

const ask = (topic: string, question: string) => mock(`/ask?topic=${topic}&question=${question}`);

/** How long the answers hold still: long enough that a press lands within it however slow the machine. */
async function guard(ms: number) {
  const { KIT } = await import("../kit/constants");
  KIT.answerGuardMs = ms;
}

/** Presses `name` as soon as the card's request changed, then once it may answer. */
async function pressBoth(card: () => HTMLElement, name: string | RegExp) {
  const { user, presses } = await opened!;
  const button = () => within(card()).getByRole("button", { name });
  await waitFor(() => expect(button()).toBeInTheDocument());
  await user.click(button());
  expect(presses).toHaveLength(0);
  await guard(0);
  await user.click(button());
  await poll(() => presses.length, (n) => expect(n).toBe(1));
}
let opened: { user: Awaited<ReturnType<typeof openApp>>["user"]; presses: ReturnType<typeof sentFrames> } | undefined;

async function open(route: string) {
  const app = await openApp(route);
  await guard(60_000);
  opened = { user: app.user, presses: sentFrames(["press"]) };
  return { ...app, presses: opened.presses };
}

test("Home: a card's next question takes no press at once, its first does", async () => {
  await open("#/");
  const card = () => screen.getByRole("main", { name: "Home" }).querySelector<HTMLElement>(".ask-card[aria-label^='Fix the HUD resize']")!;
  const first = await waitFor(() => within(card()).getByRole("button", { name: "Top right" }));
  await ask("t2", "mods");
  await waitFor(() => expect(first).not.toBeInTheDocument());
  await pressBoth(card, "Not now");
});

test("Home: a card's first request answers at once", async () => {
  const { user, presses } = await open("#/");
  await user.click(await screen.findByRole("button", { name: "Top right" }));
  await poll(() => presses.length, (n) => expect(n).toBe(1));
});

test("Overview: a card's next request takes no press at once", async () => {
  await open("#/p/dashboard/overview");
  const card = () => screen.getByRole("group", { name: "Release notes" });
  const first = await waitFor(() => within(card()).getByRole("button", { name: "Allow once" }));
  await mock("/command-approval?topic=t3");
  await waitFor(() => expect(card()).toHaveTextContent("deploy.sh"));
  expect(first).not.toBeInTheDocument();
  await pressBoth(card, "Allow once");
});

test("Command mode: a card's next question takes no press at once", async () => {
  await open("#/");
  const { PriorityCards } = await import("./PriorityCards");
  const { container } = render(<PriorityCards />);
  const card = () => container.querySelector<HTMLElement>("[aria-label^='Fix the HUD resize']")!;
  const first = await waitFor(() => within(card()).getByRole("button", { name: "Top right" }));
  await ask("t2", "mods");
  await waitFor(() => expect(first).not.toBeInTheDocument());
  await pressBoth(card, "Not now");
});

test("a digit or Ctrl+Enter held down answers no question", async () => {
  const { presses } = await open("#/topic/t2");
  await waitFor(() => expect(all(".question .option__number")).not.toHaveLength(0));
  fireEvent.keyDown(document.body, { key: "1", code: "Digit1", repeat: true });
  fireEvent.keyDown(document.body, { key: "Enter", code: "Enter", ctrlKey: true, repeat: true });
  expect(location.hash).toBe("#/topic/t2");
  expect(presses).toHaveLength(0);
  fireEvent.keyDown(document.body, { key: "Enter", code: "Enter", ctrlKey: true });
  await poll(() => presses.length, (n) => expect(n).toBe(1));
});
