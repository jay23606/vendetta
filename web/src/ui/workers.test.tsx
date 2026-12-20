// Workers (docs/app-protocol.md, "Workers"): every chat shows its worker's icon in its place on its
// row and header, in the name's stead, named on hover and in its label; on a worker's own pairing other workers' chats stay listed and readable
// but read-only.
import { expect, test } from "vitest";
import { all, mock, openApp, row, screen, sentFrames, waitFor, within } from "../test/app";

const DESK = "00112233aabbccdd";

const iconOf = (el: ParentNode) => el.querySelector<HTMLElement>(".place-mark[data-icon]");

test("on a fleet each chat's row and header show its worker's icon, its name on hover", async () => {
  const { user } = await openApp("#/", {
    before: async () => {
      await mock("/fleet?on");
      await mock("/on-workers");
    },
  });
  // vm is a Mac: apple; desk runs Linux. The name is the label's and the hover's, never drawn.
  await waitFor(() => expect(iconOf(row("Checkout copy"))?.dataset.icon).toBe("apple"));
  expect(iconOf(row("Checkout copy"))).toHaveAccessibleName("On vm");
  expect(iconOf(row("Checkout copy"))).toHaveAttribute("title", "Runs on vm");
  expect(iconOf(row("Checkout copy"))?.textContent).toBe("");
  expect(iconOf(row("Product photos"))?.dataset.icon).toBe("linux");
  expect(iconOf(row("Product photos"))).toHaveAccessibleName("On desk");
  // A sandbox's place on its avatar corner badge: its worker's icon, with its sandbox named for assistive tech and hover.
  expect(iconOf(row("Pantry sync"))).toHaveAccessibleName("On desk · sandbox groceries");
  expect(iconOf(row("Pantry sync"))?.textContent).toBe("");
  // Project headers carry no host icons.
  const project = all(".sidebar .project").find((el) => el.querySelector(".project__name")?.textContent === "vendetta")!;
  expect(project.querySelector(".worker-mark")).toBeNull();
  await user.click(row("Checkout copy").querySelector<HTMLElement>(".row__link")!);
  await waitFor(() => expect(document.querySelector(".chat__head .chat__title p .row__host")).toHaveAccessibleName("On vm"));
  expect(document.querySelector<HTMLElement>(".chat__head .chat__title p .row__host")?.dataset.icon).toBe("apple");
  expect(document.querySelector(".chat__head .chat__title p .row__host")?.textContent).toBe("");
});

test("off a fleet no chat shows a worker icon", async () => {
  await openApp("#/");
  await waitFor(() => row("Checkout copy"));
  expect(all(".sidebar .place-mark[data-icon], .sidebar .worker-mark__icon")).toHaveLength(0);
});

test("on a worker's pairing another worker's chat is listed and reads, but takes no input: no composer, no answers, a read-only menu", async () => {
  const { user } = await openApp("#/", {
    width: 1280,
    height: 900,
    before: async () => {
      await mock("/fleet?paired");
      await mock("/on-workers?vm=t2,t3");
    },
  });
  // Listed, its icon and an unreachable mark; desk's own chats take input.
  await waitFor(() => expect(within(row("Checkout copy")).getByRole("img", { name: "On vm, unreachable" })).toBeInTheDocument());
  expect(within(row("Product photos")).queryByRole("img", { name: /unreachable/ })).toBeNull();
  // Its menu keeps opening, muting, marking read, and the owner's own Snooze and Settle; nothing that changes it.
  await user.pointer({ keys: "[MouseRight]", target: row("Checkout copy") });
  const items = (await screen.findAllByRole("menuitem")).map((item) => item.textContent?.trim().replace(/\+$/, ""));
  expect(items.filter((label) => !["Open Chat", "Open in new window", "Mute", "Unmute", "Mark as Read", "Snooze…", "Settle"].includes(label ?? ""))).toEqual([]);
  expect(items).toContain("Mute");
  await user.keyboard("{Escape}");
  // Opened, it reads: its messages show, with the kit's note in the composer's place.
  await user.click(row("Checkout copy").querySelector<HTMLElement>(".row__link")!);
  const column = () => within(document.querySelector<HTMLElement>(".chat__column")!);
  await waitFor(() => expect(column().getByText(/Almost yours/)).toBeInTheDocument());
  expect(screen.getByText("vm can't be reached from here, so this chat is read-only.")).toBeInTheDocument();
  expect(document.querySelector(".chat__column .composer")).toBeNull();
  expect(screen.queryByRole("button", { name: "View terminal" })).toBeNull();
  expect(column().queryAllByRole("button", { name: "Reply" })).toHaveLength(0);
  // A question on vm shows its options, which take no answer here.
  await user.click(row("Fix the HUD resize").querySelector<HTMLElement>(".row__link")!);
  const question = await waitFor(() => document.querySelector<HTMLElement>(".question")!);
  for (const option of within(question).getAllByRole("radio")) expect(option).toBeDisabled();
  // An approval on vm shows no buttons.
  await user.click(row("Release notes").querySelector<HTMLElement>(".row__link")!);
  await waitFor(() => expect(column().getByTestId("approval-card")).toBeInTheDocument());
  expect(within(column().getByTestId("approval-card")).queryByRole("button", { name: "Allow once" })).toBeNull();
  expect(sentFrames(["send", "press"])).toHaveLength(0);
});

test("a worker's pairing never falls back to the coordinator and stays on its own endpoint", async () => {
  await openApp("#/", { before: () => mock("/fleet?paired") });
  const { store } = await import("../model/store");
  await waitFor(() => expect(store.pairedWorker).toBe(DESK));
  expect(store.coordinator).toBe(false);
  expect(store.direct).toBeNull();
});

test("an empty list, a worker leaving its coordinator, and unpairing each forget the workers", async () => {
  await openApp("#/", { before: () => mock("/fleet?paired") });
  const { store } = await import("../model/store");
  const kept = () => localStorage.getItem("vendetta.workerList");
  await waitFor(() => expect(store.workerList).toHaveLength(2));
  expect(kept()).not.toBeNull();
  // An empty list is no fleet.
  await mock("/fleet?empty");
  await waitFor(() => expect(store.workerList).toHaveLength(0));
  expect(kept()).toBeNull();
  await mock("/fleet?vm=unreachable");
  await waitFor(() => expect(store.workerList).toHaveLength(2));
  // desk leaves its coordinator: back, it names no `self_worker` and no workers.
  await mock("/fleet?left");
  await waitFor(() => expect(store.pairedWorker).toBeUndefined());
  expect(store.workerList).toHaveLength(0);
  expect(kept()).toBeNull();
  await mock("/fleet?on");
  await mock("/fleet?vm=linked");
  await waitFor(() => expect(store.workerList).toHaveLength(2));
  await store.unpair();
  expect(store.workerList).toHaveLength(0);
  expect(kept()).toBeNull();
});
