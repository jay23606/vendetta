// The By project tree following the screen (the "Projects follow the open chat" option) and the fold buttons.
import { expect, test } from "vitest";
import { all, go, mock, openApp, screen, waitFor, within } from "../test/app";

const groupRows = (name: string) => all(".row", screen.getByRole("region", { name }));
const header = (name: string) => all(".sidebar .project").find((el) => el.dataset.project === name)!;
const fold = (name: string) => header(name).querySelector<HTMLElement>(".project__fold")!;
const projects = () => all(".sidebar .project").map((el) => el.dataset.project!);
const follow = { followProjects: "true" };

test("a chat open in a project shows that project in full and folds the others", async () => {
  await openApp("#/topic/t4", { prefs: follow });
  await mock("/topics?group=g-shop&n=4");
  await waitFor(() => expect(groupRows("acme-art.shop").length).toBeGreaterThan(5));
  // Past the per-project limit: every agent, and no See all.
  expect(within(screen.getByRole("region", { name: "acme-art.shop" })).queryByRole("link", { name: /See all/ })).toBeNull();
  for (const other of projects().filter((p) => p !== "acme-art.shop")) {
    expect(groupRows(other)).toHaveLength(0);
    expect(fold(other)).toHaveAttribute("aria-expanded", "false");
  }
  expect(fold("acme-art.shop")).toHaveAttribute("aria-expanded", "true");
});

test("opening a chat in another project moves the focus there", async () => {
  await openApp("#/topic/t4", { prefs: follow });
  await waitFor(() => expect(groupRows("acme-art.shop").length).toBeGreaterThan(0));
  go("#/topic/t1");
  await waitFor(() => expect(groupRows("acme-art.shop")).toHaveLength(0));
  expect(all(".row", screen.getByRole("region", { name: "vendetta" })).length).toBeGreaterThan(0);
});

test("home folds every project, and the project page focuses its project", async () => {
  await openApp("#/", { prefs: follow });
  await waitFor(() => expect(projects().length).toBeGreaterThan(1));
  for (const name of projects()) expect(groupRows(name)).toHaveLength(0);
  go("#/project/acme-art.shop");
  await waitFor(() => expect(groupRows("acme-art.shop").length).toBeGreaterThan(0));
  expect(groupRows("vendetta")).toHaveLength(0);
});

test("a folded header counts its running agents, and an open one does not", async () => {
  await openApp("#/", { prefs: follow });
  await waitFor(() => expect(header("vendetta")).toBeTruthy());
  const running = () => header("vendetta").querySelector(".project__running");
  expect(running()).toHaveTextContent(/^[1-9]\d*$/);
  expect(running()?.querySelector(".state-dot")).not.toBeNull();
  go("#/topic/t1");
  await waitFor(() => expect(header("vendetta").querySelector(".project__running")).toBeNull());
});

test("the chevron folds the focused project while its chat is open, and opens another; changing project resets it", async () => {
  const { user } = await openApp("#/topic/t4", { prefs: follow });
  await waitFor(() => expect(groupRows("acme-art.shop").length).toBeGreaterThan(0));
  expect(fold("acme-art.shop")).toHaveAccessibleName(/^Hide /);
  await user.click(fold("acme-art.shop"));
  await waitFor(() => expect(groupRows("acme-art.shop")).toHaveLength(0));
  expect(location.hash).toBe("#/topic/t4");
  expect(fold("acme-art.shop")).toHaveAccessibleName(/^Show /);
  await user.click(fold("vendetta"));
  await waitFor(() => expect(groupRows("vendetta").length).toBeGreaterThan(0));
  go("#/topic/t1");
  await waitFor(() => expect(groupRows("vendetta").length).toBeGreaterThan(0));
  go("#/topic/t4");
  await waitFor(() => expect(groupRows("acme-art.shop").length).toBeGreaterThan(0));
  expect(groupRows("vendetta")).toHaveLength(0);
});

test("with the option off the folds are manual and the limit applies", async () => {
  const { user } = await openApp("#/topic/t4", { prefs: { followProjects: "false" } });
  await mock("/topics?group=g-shop&n=4");
  await waitFor(() => expect(groupRows("acme-art.shop")).toHaveLength(5));
  expect(groupRows("vendetta").length).toBeGreaterThan(0);
  await user.click(fold("vendetta"));
  await waitFor(() => expect(groupRows("vendetta")).toHaveLength(0));
  expect(header("vendetta").querySelector(".project__running")).not.toBeNull();
  expect(header("acme-art.shop").querySelector(".project__running")).toBeNull();
});

test("Settings turns the option on and off", async () => {
  const { user } = await openApp("#/settings", { prefs: { followProjects: "false" } });
  const toggle = await screen.findByRole("switch", { name: "Projects follow the open chat" });
  expect(toggle).not.toBeChecked();
  await user.click(toggle);
  expect(toggle).toBeChecked();
  expect(localStorage.getItem("vendetta.followProjects")).toBe("true");
});

test("a manager's team folds from a chevron on its row; no rail is drawn", async () => {
  const { user } = await openApp("#/topic/t1", { prefs: follow });
  await waitFor(() => expect(all(".sidebar .row--team").length).toBeGreaterThan(0));
  expect(document.querySelector(".team-rail, .team-strip")).toBeNull();
  const manager = all(".sidebar .row--team")[0];
  const button = manager.querySelector<HTMLElement>(".team-fold")!;
  expect(button).toHaveAccessibleName(/^Hide \d+ agents?$/);
  expect(button).toHaveAttribute("title", button.getAttribute("aria-label")!);
  await user.click(button);
  await waitFor(() => expect(manager.querySelector(".team-fold")).toHaveAccessibleName(/^Show \d+ agents?$/));
});
