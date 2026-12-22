// A manager's team folds beneath it, remembered on this device. Each project header starts an
// agent in that project via +, counts its agents by state, and stays listed once its chats end.
import { expect, test } from "vitest";
import { launched, mock, openApp, poll, projectGroup, recordId, screen, waitFor, within } from "../test/app";

const newChat = () => within(screen.getByRole("dialog", { name: /^New (agent|manager)$/ }));

test("counts each project's agents by state beside its name in the tree, and starts an agent there from its +", async () => {
  const { user } = await openApp();
  const group = (name: string) => within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name });
  const counts = (scope: Element) => scope.querySelector(".state-counts");
  await waitFor(() => expect(counts(group("vendetta").querySelector(".project")!)).toHaveAttribute("aria-label", "1 approval required, 1 question waiting, 1 working, 1 starting, 2 ended"));
  // Open, it marks only who needs the owner: its rows show the rest.
  expect([...counts(group("vendetta").querySelector(".project")!)!.querySelectorAll<HTMLElement>(".project__mark")].map((mark) => mark.dataset.state)).toEqual(["approval", "question"]);
  expect(counts(group("acme-art.shop").querySelector(".project")!)).toHaveAttribute("aria-label", "2 ready, 1 ended");
  await user.click(projectGroup("vendetta").getByRole("button", { name: "Start an agent in vendetta" }));
  await waitFor(() => expect(newChat().getByRole("button", { name: /^Project: / })).toHaveAccessibleName("Project: vendetta"));
  expect(newChat().getByRole("button", { name: "Type: Agent" })).toBeInTheDocument();
  await user.type(newChat().getByRole("textbox", { name: "First message" }), "Tidy the README");
  await user.click(newChat().getByRole("button", { name: "Start the agent in vendetta" }));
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
  await user.click(newChat().getByRole("button", { name: "Start the agent in homelab" }));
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

test("a project shared with this person before any chat ran there starts an agent at the sharer's from +, until they go out of reach", async () => {
  const { user } = await openApp("#/", { before: () => mock("/sharing?on") });
  const group = () => within(document.querySelector<HTMLElement>(".sidebar")!).getByRole("region", { name: "qa-hello · Ana" });
  const start = () => within(group()).queryByRole("button", { name: "Start an agent in qa-hello · Ana" });
  await waitFor(() => expect(start()).toBeInTheDocument());
  await user.click(start()!);
  await poll(launched, (l) => expect(l.map((x) => x.group)).toEqual(["g-peer-ana-qa-hello"]));
  await mock("/sharing/peer?name=ana&state=unreachable");
  await waitFor(() => expect(start()).not.toBeInTheDocument());
});

test("a sandbox project with no chat yet is known by its record starting in its sandbox, so its agents take no login", async () => {
  await openApp("#/", { before: async () => { await mock("/fleet-places"); await mock("/default-place?project=homelab&place=homelab"); } });
  const { store } = await import("../model/store");
  await waitFor(() => expect(store.isOnline).toBe(true));
  await store.refreshProjects();
  expect(store.projectRecord("homelab")?.defaultPlace).toBe("homelab");
  expect(Object.values(store.state.groups).some((g) => g.name === "homelab" && g.sandbox)).toBe(false);
  expect(store.launchPlace("homelab")).toBe("sandbox");
  expect(store.launchPlace("vendetta")).not.toBe("sandbox");
});
