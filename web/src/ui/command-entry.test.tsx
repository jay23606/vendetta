// Command mode's entry takes nothing away: the palette still lists every screen the sidebar's nav had, and
// Command, with its key; a phone's tab bar keeps the plugins' screens in More.
// That the phone's tab bar fits on screen is layout: e2e/command-entry.spec.ts.
import { expect, test } from "vitest";
import { all, openApp, screen, waitFor, within } from "../test/app";

test("the palette's actions list every screen the nav had, and Command with its key", async () => {
  const { user } = await openApp("#/", { width: 1440, height: 900 });
  await user.keyboard("{Control>}k{/Control}");
  await user.type(await screen.findByRole("combobox"), ">");
  const names = () => all("[role=option] .switcher__title", screen.getByRole("dialog", { name: "Search" })).map((el) => el.textContent);
  await waitFor(() => expect(names()).toEqual(expect.arrayContaining(["Overview", "Apps", "Changes", "Issues", "Tasks", "Calendar", "Schedules", "Settings", "History", "New agent", "Select agents", "Talk to Master", "Command mode"])));
  const command = all("[role=option]", screen.getByRole("dialog", { name: "Search" })).find((el) => el.textContent?.startsWith("Start Command mode"))!;
  expect(command).toHaveTextContent(/K$/);
});

test("a phone's tab bar keeps Inbox, Tasks and More, with the plugins' screens in More", async () => {
  const { user } = await openApp("#/", { width: 390, height: 844 });
  const tabs = () => all(".tabbar__item").map((el) => el.getAttribute("aria-label"));
  await waitFor(() => expect(tabs().map((t) => t?.split(",")[0])).toEqual(expect.arrayContaining(["Inbox", "Tasks", "More"])));
  expect(within(document.querySelector<HTMLElement>(".list-head")!).getByRole("button", { name: "New agent" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "More" }));
  for (const name of ["Apps", "Changes", "Issues", "Schedules", "History", "Settings"]) expect(await screen.findByRole("menuitem", { name: new RegExp(`^${name}`) })).toBeInTheDocument();
});
