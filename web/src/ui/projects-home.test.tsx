// A manager's team folds beneath it, remembered on this device. Each project header starts an
// agent in that project via +, counts its agents by state, and stays listed once its chats end.
import { expect, test } from "vitest";
import { launched, mock, openApp, poll, projectGroup, recordId, screen, waitFor, within } from "../test/app";

const newChat = () => within(screen.getByRole("dialog", { name: "New chat" }));

for (const size of [
  { name: "phone", width: 390, height: 844 },
  { name: "desktop", width: 1280, height: 800 },
]) {
  test(`a new sandbox project shows on home with no agents, building then running, and opens to New agent (${size.name})`, async () => {
    const { user } = await openApp("#/", { width: size.width, height: size.height, before: () => mock("/empty") });
    await user.click(screen.getAllByRole("button", { name: "More" })[0]);
    await user.click(await screen.findByRole("menuitem", { name: "New project" }));
    const sheet = () => within(document.querySelector<HTMLElement>("dialog[open]")!);
    await user.type(await waitFor(() => sheet().getByRole("textbox", { name: "Project name" })), "groceries");
    await user.click(sheet().getByRole("button", { name: "Create" }));
    const project = () => within(within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name: "groceries" }));
    // While its sandbox is made it is listed already, as building.
    await waitFor(() => expect(project().getByLabelText("Sandbox building")).toBeInTheDocument());
    await waitFor(() => expect(sheet().getByRole("button", { name: "Done" })).toBeInTheDocument(), { timeout: 10_000 });
    // The job's end rereads the projects: running, no agents, without a reload.
    await waitFor(() => expect(project().getByLabelText("Sandbox running")).toBeInTheDocument());
    expect(within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name: "groceries" }).querySelectorAll(".row")).toHaveLength(0);
    await user.click(sheet().getByRole("button", { name: "Done" }));
    // Its header opens the project, which offers New agent.
    await user.click(within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name: "groceries" }).querySelector(".project__toggle")!);
    const main = within(await screen.findByRole("main", { name: "groceries" }));
    expect(main.getByText("No agents")).toBeInTheDocument();
    await user.click(main.getAllByRole("button", { name: "New agent" })[0]);
    const chat = within(await screen.findByRole("dialog", { name: "New chat" }));
    expect(chat.getByRole("button", { name: /^Project: / })).toHaveAccessibleName("Project: groceries");
  });
}

test("counts each project's agents by state beside its name in the tree, and starts an agent there from its +", async () => {
  const { user } = await openApp();
  const group = (name: string) => within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name });
  const counts = (scope: Element) => scope.querySelector(".state-counts");
  await waitFor(() => expect(counts(group("vendetta").querySelector(".project")!)).toHaveAttribute("aria-label", "1 approval required, 1 question waiting, 1 running, 1 starting, 2 exited"));
  expect(counts(group("vendetta").querySelector(".project")!)!.querySelectorAll(".state-dot")).toHaveLength(5);
  expect(counts(group("acme-art.shop").querySelector(".project")!)).toHaveAttribute("aria-label", "3 ready, 1 exited");
  await user.click(projectGroup("vendetta").getByRole("button", { name: "Start an agent in vendetta" }));
  await waitFor(() => expect(newChat().getByRole("button", { name: /^Project: / })).toHaveAccessibleName("Project: vendetta"));
  expect(newChat().getByRole("button", { name: "Type: Agent" })).toBeInTheDocument();
  await user.type(newChat().getByRole("textbox", { name: "First message" }), "Tidy the README");
  await user.click(newChat().getByRole("button", { name: "Start in vendetta" }));
  await poll(launched, (l) => expect(l.map((x) => x.project_id)).toEqual([recordId("vendetta")]));
});

test("a project whose chats are all gone stays in the tree, and starts an agent from +", async () => {
  const { user } = await openApp("#/");
  const group = (name: string) => within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name });
  await waitFor(() => group("vendetta"));
  await mock("/group?name=homelab");
  await waitFor(() => expect(group("homelab").querySelector(".state-counts")).toHaveAttribute("aria-label", "No agents"));
  await user.click(within(group("homelab")).getByRole("button", { name: "Start an agent in homelab" }));
  await waitFor(() => expect(newChat().getByRole("button", { name: /^Project: / })).toHaveAccessibleName("Project: homelab"));
  await user.type(newChat().getByRole("textbox", { name: "First message" }), "Renew the certificates");
  await user.click(newChat().getByRole("button", { name: "Start in homelab" }));
  await poll(launched, (l) => expect(l.map((x) => x.project_id)).toEqual([recordId("homelab")]));
});

test("New agent from a project Vendetta knows no folder for picks none, never another project", async () => {
  const { user } = await openApp("#/");
  const group = (name: string) => within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name });
  await waitFor(() => group("vendetta"));
  await mock("/group?name=aquarium");
  await user.click(await waitFor(() => within(group("aquarium")).getByRole("button", { name: "Start an agent in aquarium" })));
  const picker = () => newChat().getByRole("button", { name: /^Project: / });
  await waitFor(() => expect(picker()).toHaveTextContent(/^Choose a project$/));
  expect(picker()).toHaveAccessibleName("Project: none");
});
