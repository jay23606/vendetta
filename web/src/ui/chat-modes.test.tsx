// The web chat's header switch, numbered question keys, queued cards and composer chips.
import { expect, test } from "vitest";
import { all, openApp, screen, sentFrames, waitFor, within } from "../test/app";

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

test("the newest question takes 1–9, and Ctrl+Enter answers the recommended option", async () => {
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
  await waitFor(() => expect(document.querySelector(".composer__chips")).not.toBeNull());
  expect(all(".composer__context")[0]).toHaveTextContent(/%$/);
});
