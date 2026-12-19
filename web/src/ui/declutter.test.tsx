// Verifies the decluttered chat header, decluttered agent rows, unified live+exited list, and drag reorder.
import { createEvent, fireEvent } from "@testing-library/react";
import { expect, test } from "vitest";
import { mock, openApp, row, screen, waitFor } from "../test/app";

/** `event` at the page's height `y`: happy-dom's drag events take no position. */
function at(event: Event, y: number): Event {
  Object.defineProperty(event, "clientY", { value: y });
  return event;
}

test("declutters header and rows and keeps live+exited unified", async () => {
  const { user } = await openApp("#/", {
    before: async () => {
      await mock("/on-workers");
      await mock("/checkouts");
    },
  });

  // Exited chats stay inline (no Show exited agents toggle).
  expect(screen.queryByRole("button", { name: /Show .* exited/i })).toBeNull();

  // Manager row: coloured state ring on the avatar, team strip below, harness chip bottom-right, host at row end, never the word Manager.
  const mgrRow = await waitFor(() => row("Fix the HUD resize"));
  expect(mgrRow.querySelector(".chat-mark .q-mark__ring.tone-ask")).not.toBeNull();
  expect(mgrRow.querySelector(".q-mark__team")).toBeNull();
  expect(mgrRow.querySelector(".q-mark__state")).toBeNull();
  expect(mgrRow.querySelector(".team-strip")).not.toBeNull();
  expect(mgrRow.querySelector(".row__fold")).toBeNull();
  expect(mgrRow.querySelector(".team-tag--manager")).toBeNull();
  expect(mgrRow.textContent).not.toContain("Manager");
  expect(mgrRow.querySelector(".worker-icon")).toBeNull();
  expect(mgrRow.textContent).not.toContain("update available");
  // One line: harness chip at avatar bottom-right and host icon at row end; no branch or last words.
  expect(mgrRow.querySelector(".q-mark .q-mark__chip")).not.toBeNull();
  expect(mgrRow.querySelector(".row__end .row__host")).toHaveAccessibleName(/desk/);
  expect(mgrRow.querySelector(".row__where")).toBeNull();
  expect(mgrRow.querySelector(".row__subtitle, .row__bottom, .row__time")).toBeNull();

  // A muted chat dims only its avatar picture (not its ring or row); no muted bell on row or avatar.
  const muted = row("Resumed audit");
  expect(muted).toHaveClass("is-muted");
  expect(muted.querySelector(".q-mark")).toHaveClass("is-muted");
  expect(muted.querySelector(".q-mark")).not.toHaveClass("is-dim");
  expect(muted.querySelector(".muted-mark")).toBeNull();

  // A checkout's branch is no longer on its row.
  const worktreeRow = await waitFor(() => row("Web client parity"));
  expect(worktreeRow).not.toHaveTextContent("places");

  // Open the chat and verify header declutter: no Manager text pill, project, harness and model on one line, host shown, no update text.
  await user.click(mgrRow.querySelector<HTMLElement>(".row__link")!);
  const head = await waitFor(() => {
    const h = document.querySelector(".chat__head") as HTMLElement | null;
    expect(h?.textContent).toContain("Fix the HUD resize");
    return h!;
  });
  expect(head.querySelector(".chat-mark .q-mark__ring.tone-ask")).not.toBeNull();
  expect(head.querySelector(".chat-mark .q-mark__chip")).not.toBeNull();
  expect(head.querySelector(".team-tag--manager")).toBeNull();
  // Its project, harness and model share one quiet line.
  expect(head.querySelector(".chat__project")?.textContent).toMatch(/^vendetta · Claude/);
  expect(head.querySelector(".chat__update")).toBeNull();
  expect(head.querySelector(".chat__worker")).toBeNull();
  expect(head.querySelector(".chat__name .row__host")).toHaveAccessibleName(/desk/);
  expect(head.querySelector("p > .state-dot")).toBeNull();
  expect(head.querySelector("p .provider-icon")).toBeNull();
  expect(head.querySelector("p .q-counts")).not.toBeNull();
  // Read aloud as the kit reads a team: "1 running, 1 starting", no ellipsis.
  expect(head.querySelector("p .q-counts")?.getAttribute("aria-label")).toMatch(/^\d+ [a-z ]+(, \d+ [a-z ]+)*$/);
  expect(head.querySelector(".chat__state")?.textContent).toBe("Question waiting");

  // Manager with team working + pending update: green ring + "1" badge on More button.
  const docsLead = await waitFor(() => {
    const el = [...document.querySelectorAll<HTMLElement>(".sidebar .row")].find((r) => r.querySelector(".row__title")?.textContent === "Docs lead");
    expect(el).toBeTruthy();
    return el!;
  });
  expect(docsLead.querySelector(".q-mark__ring.is-team-working")).not.toBeNull();
  await user.click(docsLead.querySelector<HTMLElement>(".row__link")!);
  await waitFor(() => {
    const h = document.querySelector(".chat__head") as HTMLElement | null;
    expect(h?.textContent).toContain("Docs lead");
    expect(h?.querySelector(".q-mark__ring.is-team-working")).not.toBeNull();
    expect(h?.querySelector(".more-badge")?.textContent).toBe("1");
  });
});

test("reorders sibling rows by drag-and-drop and syncs order", async () => {
  await openApp();
  await waitFor(() => expect(document.querySelectorAll(".sidebar .row[draggable='true']").length).toBeGreaterThanOrEqual(2));

  const rows = [...document.querySelectorAll<HTMLElement>(".sidebar section.group[aria-label='vendetta'] .row[draggable='true']:not(.row--member)")];
  expect(rows.length).toBeGreaterThanOrEqual(2);
  const firstTitle = rows[0].querySelector(".row__title")!.textContent!;
  const secondTitle = rows[1].querySelector(".row__title")!.textContent!;

  const data = new Map<string, string>();
  const dt = {
    effectAllowed: "move",
    dropEffect: "move",
    types: ["text/x-vendetta-topic"],
    setData: (k: string, v: string) => data.set(k, v),
    getData: (k: string) => data.get(k) ?? "",
  };
  // Dropped on the top half of the first, the second leads.
  rows[0].getBoundingClientRect = () => DOMRect.fromRect({ x: 0, y: 100, width: 300, height: 40 });
  fireEvent.dragStart(rows[1], { dataTransfer: dt });
  fireEvent(rows[0], at(createEvent.dragOver(rows[0], { dataTransfer: dt }), 105));
  expect(rows[0]).toHaveClass("is-drop-before");
  fireEvent(rows[0], at(createEvent.drop(rows[0], { dataTransfer: dt }), 105));
  fireEvent.dragEnd(rows[1], { dataTransfer: dt });

  await waitFor(() => {
    const after = [...document.querySelectorAll<HTMLElement>(".sidebar section.group[aria-label='vendetta'] .row[draggable='true']:not(.row--member)")];
    expect(after[0].querySelector(".row__title")!.textContent).toBe(secondTitle);
    expect(after[1].querySelector(".row__title")!.textContent).toBe(firstTitle);
  });
});

test("a dragged manager's team folds for the drag, every row shrinks, and it drops only among its peers", async () => {
  await openApp();
  const vendetta = () => document.querySelector<HTMLElement>(".sidebar section.group[aria-label='vendetta']")!;
  const titles = () => [...vendetta().querySelectorAll<HTMLElement>(".row")].map((r) => r.querySelector(".row__title")!.textContent);
  await waitFor(() => expect(titles()).toContain("Web client parity"));
  const before = titles();
  const data = new Map<string, string>();
  const dt = { effectAllowed: "move", dropEffect: "move", types: ["text/x-vendetta-topic"], setData: (k: string, v: string) => data.set(k, v), getData: (k: string) => data.get(k) ?? "" };
  const manager = row("Fix the HUD resize");
  const member = row("Web client parity");
  fireEvent.dragStart(manager, { dataTransfer: dt });
  // A member takes no drop of its manager.
  expect(fireEvent.dragOver(member, { dataTransfer: dt, clientY: -1 })).toBe(true);
  expect(member).not.toHaveClass("is-drop-before");
  // Its team folds and the list shrinks to pictures and titles, a moment after the drag starts.
  await waitFor(() => expect(titles()).not.toContain("Web client parity"));
  expect(document.documentElement).toHaveClass("is-dragging-row");
  expect(row("Fix the HUD resize")).toHaveClass("is-dragged");
  // A peer takes it.
  const peer = row("Release notes");
  expect(fireEvent.dragOver(peer, { dataTransfer: dt, clientY: 1 })).toBe(false);
  fireEvent.dragEnd(row("Fix the HUD resize"), { dataTransfer: dt });
  // Cancelled, the list is as it was.
  await waitFor(() => expect(titles()).toEqual(before));
  expect(document.documentElement).not.toHaveClass("is-dragging-row");
});
