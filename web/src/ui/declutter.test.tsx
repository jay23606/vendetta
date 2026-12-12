// Verifies the decluttered chat header, decluttered agent rows, unified live+exited list, and drag reorder.
import { fireEvent } from "@testing-library/react";
import { expect, test } from "vitest";
import { mock, openApp, row, screen, waitFor } from "../test/app";

test("declutters header and rows and keeps live+exited unified", async () => {
  const { user } = await openApp("#/", {
    before: async () => {
      await mock("/on-workers");
      await mock("/checkouts");
    },
  });

  // Exited chats stay inline (no Show exited agents toggle).
  expect(screen.queryByRole("button", { name: /Show .* exited/i })).toBeNull();

  // Manager row has ManagerMark, no doubled Manager text pill, no doubled worker icon (>_) beside title.
  const mgrRow = await waitFor(() => row("Fix the HUD resize"));
  expect(mgrRow.querySelector(".manager-mark")).not.toBeNull();
  expect(mgrRow.querySelector(".team-tag--manager")).toBeNull();
  expect(mgrRow.querySelector(".worker-icon")).toBeNull();
  expect(mgrRow.textContent).not.toContain("update available");
  // Harness icon + host shown; default branch "main" is hidden on rows.
  expect(mgrRow.querySelector(".row__where-provider")).not.toBeNull();
  expect(mgrRow.querySelector(".row__where-place")?.textContent).toContain("desk");
  expect(mgrRow.querySelector(".row__where-branch")).toBeNull();

  // Non-default branch IS shown on its row.
  const worktreeRow = await waitFor(() => row("Web client parity"));
  expect(worktreeRow.querySelector(".row__where-branch")?.textContent).toBe("places");

  // Open the chat and verify header declutter: no Manager text pill, no project name, host shown, no update text.
  await user.click(mgrRow.querySelector<HTMLElement>(".row__link")!);
  const head = await waitFor(() => {
    const h = document.querySelector(".chat__head") as HTMLElement | null;
    expect(h?.textContent).toContain("Fix the HUD resize");
    return h!;
  });
  expect(head.querySelector(".manager-mark")).not.toBeNull();
  expect(head.querySelector(".team-tag--manager")).toBeNull();
  expect(head.querySelector(".chat__project")).toBeNull();
  expect(head.querySelector(".chat__update")).toBeNull();
  expect(head.querySelector(".chat__worker")).toBeNull();
  expect(head.querySelector(".chat__place")?.textContent).toContain("desk");

  // Manager with team working + pending update: green manager mark + "1" badge on More button.
  const docsLead = await waitFor(() => {
    const el = [...document.querySelectorAll<HTMLElement>(".sidebar .row")].find((r) => r.querySelector(".row__title")?.textContent === "Docs lead");
    expect(el).toBeTruthy();
    return el!;
  });
  expect(docsLead.querySelector(".manager-mark.is-team-working")).not.toBeNull();
  await user.click(docsLead.querySelector<HTMLElement>(".row__link")!);
  await waitFor(() => {
    const h = document.querySelector(".chat__head") as HTMLElement | null;
    expect(h?.textContent).toContain("Docs lead");
    expect(h?.querySelector(".manager-mark.is-team-working")).not.toBeNull();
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
  fireEvent.dragStart(rows[1], { dataTransfer: dt });
  fireEvent.dragOver(rows[0], { dataTransfer: dt });
  fireEvent.drop(rows[0], { dataTransfer: dt });

  await waitFor(() => {
    const after = [...document.querySelectorAll<HTMLElement>(".sidebar section.group[aria-label='vendetta'] .row[draggable='true']:not(.row--member)")];
    expect(after[0].querySelector(".row__title")!.textContent).toBe(secondTitle);
    expect(after[1].querySelector(".row__title")!.textContent).toBe(firstTitle);
  });
});
