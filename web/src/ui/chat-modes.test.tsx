// The web chat's header switch, numbered question keys, queued cards and composer chips.
import { expect, test } from "vitest";
import { permissionWords } from "./Composer";
import { all, mock, openApp, screen, sentFrames, waitFor, within } from "../test/app";

const header = () => within(document.querySelector<HTMLElement>(".chat__head")!);
const composerField = () => document.querySelector<HTMLElement>(".composer__row .composer__field")!;

test("the header's View switch moves between Reply, Normal and All, and the device keeps it", async () => {
  const { user } = await openApp("#/topic/t1");
  const group = await waitFor(() => header().getByRole("radiogroup", { name: "View" }));
  expect(within(group).getByRole("radio", { name: "Normal" })).toHaveAttribute("aria-checked", "true");
  await user.click(within(group).getByRole("radio", { name: "Reply" }));
  expect(within(group).getByRole("radio", { name: "Reply" })).toHaveAttribute("aria-checked", "true");
  // Reply shows the conversation alone: no tool lines.
  expect(document.querySelector(".tool-call")).toBeNull();
  await user.click(within(group).getByRole("radio", { name: "All" }));
  expect(localStorage.getItem("vendetta.chatMode")).toBe('"all"');
});

test("the header names the project, harness and model", async () => {
  await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".chat__project")?.textContent).toMatch(/Claude/));
});

test("the newest question takes 1–9", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  const card = await waitFor(() => {
    const c = document.querySelector<HTMLElement>(".question");
    expect(c).not.toBeNull();
    return within(c!);
  });
  expect(card.getAllByRole("radio")[0].querySelector(".option__number")).toHaveTextContent("1");
  expect(document.querySelector(".question__keys")).toHaveTextContent("Ctrl+Enter");
  await user.keyboard("2");
  await waitFor(() => expect(frames).toHaveLength(1));
  expect(frames[0]).toMatchObject({ type: "press" });
  // Option 2 is the pick with index 1; the mock's button data ends in it.
  expect(frames[0].data).toMatch(/:pick-\d+:1$/);
});

test("a running chat's queued messages show as cards above the composer, with a way to take one back", async () => {
  const { user } = await openApp("#/topic/t1");
  await waitFor(() => expect(composerField()).toBeTruthy());
  await user.type(composerField(), "later, please");
  await user.click(screen.getByRole("button", { name: "Queue for after this turn" }));
  const cards = await waitFor(() => {
    const list = screen.getByRole("list", { name: "Queued messages" });
    return within(list);
  });
  expect(cards.getByText("later, please")).toBeInTheDocument();
  await user.click(cards.getByRole("button", { name: "Remove queued message" }));
  await waitFor(() => expect(screen.queryByRole("list", { name: "Queued messages" })).toBeNull());
});

test("the composer shows the model as text and the context as a percent", async () => {
  await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".composer__context")).not.toBeNull());
  expect(all(".composer__context")[0]).toHaveTextContent(/%$/);
});

test("Ctrl+Enter answers the recommended option and opens the next chat that needs the owner", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".question")).not.toBeNull());
  await user.keyboard("{Control>}{Enter}{/Control}");
  await waitFor(() => expect(frames).toHaveLength(1));
  // Nothing focused: the recommended option, the first (index 0).
  expect(frames[0].data).toMatch(/:pick-\d+:0$/);
  await waitFor(() => expect(location.hash).not.toBe("#/topic/t2"));
});

test("Ctrl+Enter leaves a draft in the message box to the box", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".question")).not.toBeNull());
  await user.type(composerField(), "a note");
  await user.keyboard("{Control>}{Enter}{/Control}");
  expect(frames).toHaveLength(0);
  expect(location.hash).toBe("#/topic/t2");
});

test("tool calls opened by All close again in Normal", async () => {
  const { user } = await openApp("#/topic/t4", { before: async () => void (await mock("/tool-parts?topic=t4&extra=1")) });
  const group = await waitFor(() => header().getByRole("radiogroup", { name: "View" }));
  await user.click(within(group).getByRole("radio", { name: "All" }));
  await waitFor(() => expect(all(".tool-call.is-open").length).toBeGreaterThan(0));
  await user.click(within(group).getByRole("radio", { name: "Normal" }));
  await waitFor(() => expect(all(".tool-call.is-open")).toHaveLength(0));
});

test("on a phone the View choice leads the chat's menu", async () => {
  const { user } = await openApp("#/topic/t1", { width: 390, height: 844 });
  await user.click(await waitFor(() => header().getByRole("button", { name: /^More/ })));
  await user.click(await screen.findByText("View: Reply"));
  expect(localStorage.getItem("vendetta.chatMode")).toBe('"reply"');
});

test("Ctrl+Enter in another field, such as the chat's search, does not answer", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".question")).not.toBeNull());
  await user.click(header().getByRole("button", { name: "Search in chat" }));
  await user.keyboard("redis");
  await user.keyboard("{Control>}{Enter}{/Control}");
  expect(frames).toHaveLength(0);
  expect(location.hash).toBe("#/topic/t2");
});

test("Ctrl+Enter on a focused option answers that option, not the recommended one", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  const options = await waitFor(() => {
    const list = within(document.querySelector<HTMLElement>(".question")!).getAllByRole("radio");
    expect(list).toHaveLength(3);
    return list;
  });
  options[1].focus();
  await user.keyboard("{Control>}{Enter}{/Control}");
  await waitFor(() => expect(frames).toHaveLength(1));
  // The second option, as key 2 pressed it, and not the recommended one Ctrl+Enter takes on its own.
  expect(frames[0].data).toMatch(/:pick-\d+:1$/);
});

test("Ctrl+Enter does nothing with Shift, or with a draft in the box", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".question")).not.toBeNull());
  await user.keyboard("{Control>}{Shift>}{Enter}{/Shift}{/Control}");
  expect(frames).toHaveLength(0);
  await user.type(composerField(), "a draft");
  (document.activeElement as HTMLElement).blur();
  await user.keyboard("{Control>}{Enter}{/Control}");
  expect(frames).toHaveLength(0);
  expect(location.hash).toBe("#/topic/t2");
});

test("Ctrl+Enter on a two-page question answers the page and stays in the chat", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t4", { before: async () => void (await mock("/ask?topic=t4")) });
  await waitFor(() => expect(document.querySelector(".question")).not.toBeNull());
  await user.keyboard("{Control>}{Enter}{/Control}");
  await waitFor(() => expect(frames).toHaveLength(1));
  expect(location.hash).toBe("#/topic/t4");
});

test("Ctrl+Enter does nothing while the chat's menu is open", async () => {
  const frames = sentFrames(["press"]);
  const { user } = await openApp("#/topic/t2");
  await waitFor(() => expect(document.querySelector(".question")).not.toBeNull());
  await user.click(header().getByRole("button", { name: /^More/ }));
  await screen.findByRole("menu");
  (document.activeElement as HTMLElement | null)?.blur();
  await user.keyboard("{Control>}{Enter}{/Control}");
  expect(frames).toHaveLength(0);
  expect(location.hash).toBe("#/topic/t2");
});

const queueCards = () => within(screen.getByRole("list", { name: "Queued messages" }));
/** Queues a message on the open running chat, as the composer's Queue button does. */
async function queueMessage(user: Awaited<ReturnType<typeof openApp>>["user"], text: string, shown = true) {
  await user.type(composerField(), text);
  await user.click(screen.getByRole("button", { name: "Queue for after this turn" }));
  await waitFor(() => expect(shown ? queueCards().getByText(text) : queueCards().getByRole("button", { name: "1 more queued" })).toBeInTheDocument());
}

test("an idle chat with a queue and a waiting prompt keeps the prompt's Cancel, and the queue stays in its bar", async () => {
  const { user } = await openApp("#/topic/t1");
  await waitFor(() => expect(composerField()).toBeTruthy());
  await queueMessage(user, "later, please");
  await mock("/state?topic=t1&state=idle");
  await mock("/receipt?topic=t1&receipt=waiting&cancellable");
  await waitFor(() => expect(within(screen.getByRole("main", { name: /./ })).getByTestId("cancel-waiting")).toBeInTheDocument());
  // The queue item is the queue bar's, not a card.
  expect(queueCards().queryByText("later, please")).toBeNull();
  expect(queueCards().queryByRole("button", { name: "Remove queued message" })).toBeNull();
});

test("more than three cards open inline with Show fewer, never into an empty dialog", async () => {
  const { user } = await openApp("#/topic/t1");
  await waitFor(() => expect(composerField()).toBeTruthy());
  for (const text of ["one", "two", "three"]) await queueMessage(user, text);
  await queueMessage(user, "four", false);
  expect(queueCards().queryByText("four")).toBeNull();
  await user.click(queueCards().getByRole("button", { name: "1 more queued" }));
  expect(queueCards().getByText("four")).toBeInTheDocument();
  expect(screen.queryByRole("dialog")).toBeNull();
  await user.click(queueCards().getByRole("button", { name: "Show fewer" }));
  expect(queueCards().queryByText("four")).toBeNull();
});

test("a waiting prompt's pressed Cancel frees again when the worker's state for it changes", async () => {
  const { user } = await openApp("#/topic/t1");
  await waitFor(() => expect(composerField()).toBeTruthy());
  await mock("/receipt?topic=t1&receipt=waiting&cancellable");
  const cancel = await screen.findByTestId("cancel-waiting");
  // The press goes unanswered, so the card stays pressed.
  await mock("/delay?request=press&ms=60000");
  await user.click(cancel);
  await waitFor(() => expect(screen.getByTestId("cancel-waiting")).toBeDisabled());
  // The prompt stops being cancellable and is again: the card is free.
  await mock("/receipt?topic=t1&receipt=waiting");
  await waitFor(() => expect(screen.queryByTestId("cancel-waiting")).toBeNull());
  await mock("/receipt?topic=t1&receipt=waiting&cancellable");
  await waitFor(() => expect(screen.getByTestId("cancel-waiting")).toBeEnabled());
});

test("the composer names a permission mode in plain words", () => {
  expect(permissionWords("acceptEdits")).toBe("accept edits");
  expect(permissionWords("bypassPermissions")).toBe("bypass");
  expect(permissionWords("plan")).toBe("plan");
  expect(permissionWords("some_new-mode")).toBe("some new mode");
});
