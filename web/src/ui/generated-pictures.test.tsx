// Pictures the pictures plugin drew: a row shows one with its state at the corner, a
// manager its own with the team badge, and only a hand-set one is removed.
import { expect, test } from "vitest";
import { MOCK, agentsSent, all, go, mock, openApp, row, screen, sentFrames, waitFor, within } from "../test/app";

const mark = (title: string) => row(title).querySelector<HTMLElement>(".q-mark")!;

test("a drawn picture shows in its row with the state at its corner; a manager's with its team badge", async () => {
  await openApp("#/");
  // A member with a drawn picture: the image, the state at its bottom right.
  await waitFor(() => expect(mark("Web client parity").querySelector("img.avatar__image")).not.toBeNull());
  expect(mark("Web client parity")).toHaveClass("chat-mark", "has-picture");
  expect(mark("Web client parity").querySelector(".q-mark__state .state-dot")).not.toBeNull();
  // A manager shows its own drawn picture, its state-coloured team badge at the bottom corner and no separate state dot.
  await waitFor(() => expect(mark("Fix the HUD resize").querySelector("img.avatar__image")).not.toBeNull());
  expect(mark("Fix the HUD resize")).toHaveClass("chat-mark", "is-manager");
  expect(mark("Fix the HUD resize").querySelector(".q-mark__team")).toHaveAccessibleName("Manager, question waiting");
  expect(mark("Fix the HUD resize").querySelector(".q-mark__state")).toBeNull();
  // Without a picture, initials in the circle with the state at the corner.
  expect(mark("Checkout copy").querySelector(".avatar__initials")).toHaveTextContent("CC");
  expect(mark("Checkout copy").querySelector(".q-mark__state .state-dot")).not.toBeNull();
  expect(mark("Checkout copy").querySelector("img")).toBeNull();
});

test("the chat picture dialog previews a drawn picture and offers no Remove; a manager's header draws its row's avatar", async () => {
  const { user } = await openApp("#/topic/t1");
  const chat = within(screen.getByRole("main", { name: "Web client parity" }));
  await waitFor(() => expect(document.querySelector(".chat__head .chat-mark img.avatar__image")).not.toBeNull());
  await user.click(chat.getByRole("button", { name: "More" }));
  await user.click(await screen.findByRole("menuitem", { name: "Change picture…" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Chat picture" }));
  await waitFor(() => expect(document.querySelector(".picture__preview img.avatar__image")).not.toBeNull());
  expect(dialog.queryByRole("button", { name: "Remove picture" })).toBeNull();
  await user.click(dialog.getByRole("button", { name: "Cancel" }));

  // On a manager, the header draws the row's avatar: its drawn picture with the team badge; the owner's emoji shows everywhere.
  go("#/topic/t2");
  const again = user;
  const lead = within(await screen.findByRole("main", { name: "Fix the HUD resize" }));
  await waitFor(() => expect(document.querySelector(".chat__head .chat-mark.is-manager img.avatar__image")).not.toBeNull());
  expect(document.querySelector(".chat__head .chat-mark .q-mark__team")).not.toBeNull();
  await again.click(lead.getByRole("button", { name: "More" }));
  await again.click(await screen.findByRole("menuitem", { name: "Change picture…" }));
  const picker = within(await screen.findByRole("dialog", { name: "Chat picture" }));
  await again.click(picker.getByRole("button", { name: "🦊" }));
  await waitFor(() => expect(agentsSent("avatar").at(-1)).toMatchObject({ topic: "t2", emoji: "🦊" }));
  await waitFor(() => expect(mark("Fix the HUD resize").querySelector(".avatar__emoji")).toHaveTextContent("🦊"));
  // The topic event can show the pick before its reply closes the dialog; More is reachable once it has.
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Chat picture" })).toBeNull());
  expect(mark("Fix the HUD resize").querySelector(".q-mark__team")).not.toBeNull();
  expect(document.querySelector(".chat__head .chat-mark .avatar__emoji")).toHaveTextContent("🦊");
  await again.click(lead.getByRole("button", { name: "More" }));
  await again.click(await screen.findByRole("menuitem", { name: "Change picture…" }));
  expect(within(await screen.findByRole("dialog", { name: "Chat picture" })).getByRole("button", { name: "Remove picture" })).toBeInTheDocument();
});

test("in Simple, which has no teams, a manager shows its drawn picture in its row and its chat", async () => {
  await openApp("#/topic/t2", { prefs: { simple: "true" } });
  await waitFor(() => expect(mark("Fix the HUD resize").querySelector("img.avatar__image")).not.toBeNull());
  await waitFor(() => expect(document.querySelector(".chat__head .chat-mark img.avatar__image")).not.toBeNull());
});

test("history rows show their pictures as chat rows do: the drawn one of a chat-less conversation, a manager's with its team badge", async () => {
  const { user } = await openApp("#/");
  await user.click(await screen.findByRole("radio", { name: "History" }));
  const history = (title: string) => all(".sidebar .row--history").find((el) => el.querySelector(".row__title")?.textContent === title)?.querySelector<HTMLElement>(".q-mark");
  // Exited, without a chat: the picture history gives, the state at its corner.
  await waitFor(() => expect(history("Personal coach")).toBeDefined());
  await waitFor(() => expect(history("Personal coach")?.querySelector("img.avatar__image")).not.toBeNull());
  expect(history("Personal coach")).toHaveClass("chat-mark", "has-picture");
  expect(history("Personal coach")?.querySelector(".q-mark__state .state-dot")).not.toBeNull();
  // A live member: its chat's drawn picture.
  await waitFor(() => expect(history("Web client parity")?.querySelector("img.avatar__image")).not.toBeNull());
  // A live manager: its drawn picture with the team badge.
  await waitFor(() => expect(history("Fix the HUD resize")?.querySelector("img.avatar__image")).not.toBeNull());
  expect(history("Fix the HUD resize")?.querySelector(".q-mark__team")).not.toBeNull();
  // None at all: initials in a dimmed circle, with its state at the corner.
  expect(history("Old pricing experiment")?.querySelector(".avatar__initials")).toHaveTextContent("OP");
  expect(history("Old pricing experiment")).toHaveClass("is-dim");
  expect(history("Old pricing experiment")?.querySelector(".q-mark__state .state-dot")).not.toBeNull();
});

test("a picture whose fetches fail stays failed across chat changes until reconnect", async () => {
  await openApp("#/", { before: () => mock("/pictures-withheld?on=1") });
  const picture = () => mark("Web client parity").querySelector("img.avatar__image");
  // Each drawn picture is asked three times, then given up.
  const asked = () => {
    const counts = new Map<string, number>();
    for (const frame of sentFrames(["fetch"])) if (String(frame.blob).startsWith("gen-")) counts.set(frame.blob, (counts.get(frame.blob) ?? 0) + 1);
    return counts;
  };
  await waitFor(() => expect(asked().size && Math.min(...asked().values())).toBeGreaterThanOrEqual(3), { timeout: 8000 });
  expect(picture()).toBeNull();
  const afterGiveUp = new Map(asked());
  await mock("/pictures-withheld?on=0");
  // Ordinary chat changes do not re-request failed pictures or flicker them.
  await fetch(`${MOCK}/live`, { method: "POST", body: JSON.stringify({ topic: "t2", pins: [{ page: "plan-1", title: "Plan", blob: "page-plan-1" }] }) });
  await waitFor(() => expect(row("Fix the HUD resize")).toBeTruthy());
  expect(asked()).toEqual(afterGiveUp);
  expect(picture()).toBeNull();
  // On reconnect (new welcome), failed pictures are fetched again and show.
  await mock("/restart");
  await waitFor(() => expect(picture()).not.toBeNull(), { timeout: 8000 });
}, 20_000);

test("a picture given up on is offered again after a pause, then after a longer one, without a reconnect", async () => {
  const testing = globalThis as unknown as { VENDETTA_TEST?: Record<string, unknown> };
  testing.VENDETTA_TEST = { FETCH_AGAIN_MS: 200 };
  try {
    await openApp("#/", { before: () => mock("/pictures-withheld?on=1") });
    const picture = () => mark("Web client parity").querySelector("img.avatar__image");
    const fewest = () => {
      const counts = new Map<string, number>();
      for (const frame of sentFrames(["fetch"])) if (String(frame.blob).startsWith("gen-")) counts.set(frame.blob, (counts.get(frame.blob) ?? 0) + 1);
      return counts.size ? Math.min(...counts.values()) : 0;
    };
    // Given up after three asks, each is asked again after the first pause.
    await waitFor(() => expect(fewest()).toBeGreaterThan(3), { timeout: 8000 });
    expect(picture()).toBeNull();
    // Once Vendetta has it again, the second pause's asks show it on the same connection.
    await mock("/pictures-withheld?on=0");
    await waitFor(() => expect(picture()).not.toBeNull(), { timeout: 8000 });
  } finally {
    delete testing.VENDETTA_TEST;
  }
}, 20_000);
