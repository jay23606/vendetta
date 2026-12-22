// A request's answers hold still a moment from when they come to stand where they do: a press on its way was meant for
// what stood there before. A key held down answers nothing.
import { act, fireEvent } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { all, mock, openApp, poll, screen, sentFrames, waitFor, within } from "../test/app";

/** How long the answers hold still here: until `settle`, however slow the machine. */
const HOLD = 61_234;
const holds: (() => void)[] = [];
beforeEach(() => {
  holds.length = 0;
  const later = globalThis.setTimeout;
  vi.spyOn(globalThis, "setTimeout").mockImplementation(((run: () => void, ms?: number, ...rest: unknown[]) => (ms === HOLD ? void holds.push(run) : later(run, ms, ...rest))) as typeof setTimeout);
});
afterEach(() => vi.restoreAllMocks());
/** The moment passes. */
const settle = () => act(() => holds.splice(0).forEach((run) => run()));

const open = async (route: string) => ({ ...(await openApp(route, { answersHold: HOLD })), presses: sentFrames(["press"]) });
type Open = Awaited<ReturnType<typeof open>>;
const ask = (topic: string, question: string) => mock(`/ask?topic=${topic}&question=${question}`);

/** `button` takes no press now, and takes one once the moment passed. */
async function heldThenPressed({ user, presses }: Pick<Open, "user" | "presses">, button: () => HTMLElement) {
  const before = presses.length;
  await waitFor(() => expect(button()).toHaveAttribute("aria-disabled", "true"));
  await user.click(button());
  settle();
  expect(button()).not.toHaveAttribute("aria-disabled");
  expect(presses).toHaveLength(before);
  await user.click(button());
  await poll(() => presses.length, (n) => expect(n).toBe(before + 1));
}

/** `button` just moved: the first press finds it so and answers nothing, and one after the moment does. */
async function refusedThenPressed({ user, presses }: Pick<Open, "user" | "presses">, button: () => HTMLElement) {
  const before = presses.length;
  await user.click(button());
  expect(button()).toHaveAttribute("aria-disabled", "true");
  settle();
  expect(button()).not.toHaveAttribute("aria-disabled");
  expect(presses).toHaveLength(before);
  await user.click(button());
  await poll(() => presses.length, (n) => expect(n).toBe(before + 1));
}

/** The chats that wait on every screen here: the one whose card stands higher is answered, and the other's moves up. The
 * page has no layout here, so each card stands as far down as its number among them. */
async function lowerMovesUp({ user, presses }: Pick<Open, "user" | "presses">, cards: () => HTMLElement[]): Promise<() => HTMLElement> {
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    return new DOMRect(0, 100 * cards().findIndex((card) => card.contains(this)), 300, 30);
  });
  const titles = ["Fix the HUD resize", "Release notes"];
  const titled = (title: string) => cards().find((card) => card.getAttribute("aria-label")?.startsWith(title));
  await waitFor(() => expect(titles.every(titled)).toBe(true));
  const [upper, lower] = titles.sort((a, b) => cards().indexOf(titled(a)!) - cards().indexOf(titled(b)!));
  const answer = (title: string) => within(titled(title)!).getAllByRole("button", { name: /^(Allow once|Top right)/ })[0];
  // A card drawn before the other's came moved then.
  await waitFor(() => {
    settle();
    for (const title of titles) expect(answer(title)).not.toHaveAttribute("aria-disabled");
  });
  await user.click(answer(upper));
  await poll(() => presses.length, (n) => expect(n).toBe(1));
  await waitFor(() => expect(titled(upper)).toBeUndefined());
  return () => answer(lower);
}

const homeCards = () => all(".ask-card", screen.getByRole("main", { name: "Home" }));

test("Home: a card just come takes no press at once", async () => {
  const app = await open("#/");
  await heldThenPressed(app, () => screen.getByRole("button", { name: "Top right" }));
});

test("Home: neither does a card's next question", async () => {
  const app = await open("#/");
  const card = () => homeCards().find((el) => el.getAttribute("aria-label")?.startsWith("Fix the HUD resize"))!;
  const first = await waitFor(() => within(card()).getByRole("button", { name: "Top right" }));
  settle();
  await ask("t2", "mods");
  await waitFor(() => expect(first).not.toBeInTheDocument());
  await heldThenPressed(app, () => within(card()).getByRole("button", { name: "Not now" }));
});

test("Home: nor a card that moves up into another's place", async () => {
  const app = await open("#/");
  await refusedThenPressed(app, await lowerMovesUp(app, homeCards));
});

test("Overview: a card's next request takes no press at once", async () => {
  const app = await open("#/p/dashboard/overview");
  const card = () => screen.getByRole("group", { name: "Release notes" });
  const first = await waitFor(() => within(card()).getByRole("button", { name: "Allow once" }));
  settle();
  await mock("/command-approval?topic=t3");
  await waitFor(() => expect(card()).toHaveTextContent("deploy.sh"));
  expect(first).not.toBeInTheDocument();
  await heldThenPressed(app, () => within(card()).getByRole("button", { name: "Allow once" }));
});

test("Overview: nor does a card that moves up into another's place", async () => {
  const app = await open("#/p/dashboard/overview");
  await refusedThenPressed(app, await lowerMovesUp(app, () => all(".dash-lane:first-of-type .dash-card")));
});

test("Command mode: nor a card that moves up into another's place, by its button", async () => {
  const app = await open("#/");
  act(() => app.store.enterCommand());
  const answers = await lowerMovesUp(app, () => all("[data-testid='priority-card']"));
  await refusedThenPressed(app, answers);
});

test("Command mode: A answers no approval that just took another's place", async () => {
  const { store, presses } = await open("#/");
  act(() => store.enterCommand());
  const card = (title: string) => all("[data-testid='priority-card']").find((el) => el.getAttribute("aria-label")?.startsWith(title));
  const allow = () => fireEvent.keyDown(document.body, { key: "a", code: "KeyA" });
  await waitFor(() => expect(card("Release notes")).toBeDefined());
  settle();
  allow();
  await waitFor(() => expect(card("Release notes")).toBeUndefined());
  await mock("/command-approval?topic=t4");
  await waitFor(() => expect(card("Checkout copy")).toBeDefined());
  allow();
  settle();
  allow();
  await poll(() => presses.map((p) => String(p.data)), (data) => expect(data).toEqual(["a:t3dialog:allow", expect.stringMatching(/^a:t4dialog\d+:allow$/)]));
});

test("Chat: an approval just come takes no press at once", async () => {
  const app = await open("#/topic/t3");
  await heldThenPressed(app, () => within(screen.getByTestId("approval-card")).getByRole("button", { name: "Allow once" }));
});

test("Chat: nor does the dialog that asks again before a request that can't show whole is allowed", async () => {
  const app = await open("#/topic/t4");
  await mock("/command-approval?topic=t4&call=partial");
  const card = await waitFor(() => screen.getByTestId("approval-card"));
  settle();
  await app.user.click(within(card).getByRole("button", { name: "Allow once" }));
  await heldThenPressed(app, () => within(screen.getByRole("dialog")).getByRole("button", { name: "Allow once" }));
});

test("Chat: a second press on a question's first page answers nothing of its next", async () => {
  const app = await open("#/topic/t9");
  await ask("t9", "release");
  // Its newest page stands last.
  const page = () => all(".question").at(-1)!;
  const option = () => within(page()).getAllByRole("radio")[0];
  await waitFor(() => expect(page()).toHaveTextContent("1 of 2"));
  await heldThenPressed(app, option);
  await waitFor(() => expect(page()).toHaveTextContent("2 of 2"));
  await heldThenPressed(app, option);
});

test("Chat: a digit or Ctrl+Enter answers no question it was held down for, nor one just come", async () => {
  const { presses } = await open("#/topic/t2");
  await waitFor(() => expect(all(".question .option__number")).not.toHaveLength(0));
  const press = (repeat: boolean) => {
    fireEvent.keyDown(document.body, { key: "1", code: "Digit1", repeat });
    fireEvent.keyDown(document.body, { key: "Enter", code: "Enter", ctrlKey: true, repeat });
  };
  press(false);
  settle();
  press(true);
  expect(location.hash).toBe("#/topic/t2");
  expect(presses).toHaveLength(0);
  fireEvent.keyDown(document.body, { key: "Enter", code: "Enter", ctrlKey: true });
  await poll(() => presses.length, (n) => expect(n).toBe(1));
});
