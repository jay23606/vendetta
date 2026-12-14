// The usage plugin's Usage page against the fixture snapshots: nav badge and
// status, Claude / Antigravity / Codex / omp quotas, shared logins per person,
// top consumer leaderboard and project/team rows, filters, Refresh, empty state,
// and narrow table column hiding.
import { describe, expect, test } from "vitest";
import { $, all, mock, openApp, screen, waitFor, within } from "../test/app";

const usageEl = () => screen.getByRole("main", { name: "Usage" });
const usage = () => within(usageEl());

const navItem = () => {
  const found = all(".sidebar .nav-item").find((el) => el.textContent?.includes("Usage"));
  if (!found) throw new Error("no Usage nav item");
  return found;
};

const navStatus = () => {
  const el = navItem().querySelector<HTMLElement>(".nav-item__status");
  if (!el) throw new Error("no Usage nav status");
  return el;
};

const usageActions = async () =>
  (JSON.parse(await mock("/ui-actions")) as { plugin: string; node: string }[]).filter((a) => a.plugin === "usage");

const toast = () => {
  const found = document.querySelector<HTMLElement>(".toast");
  if (!found) throw new Error("no toast");
  return found;
};

async function openUsage(width: number, height: number, extra = "") {
  const app = await openApp("#/", { width, height });
  await mock(`/usage?on=1${extra}`);
  window.location.hash = "#/p/usage/usage";
  await waitFor(() => usage().getByRole("region", { name: "Claude" }));
  return app;
}

for (const size of [
  { name: "wide", width: 1600, height: 1000 },
  { name: "narrow", width: 390, height: 844 },
]) {
  describe(size.name, () => {
    const narrow = size.name === "narrow";

    test(`shows all providers, shared logins, and top consumers with phone column hiding (${size.name})`, async () => {
      const { user } = await openUsage(size.width, size.height);

      if (!narrow) {
        await waitFor(() => expect(navStatus().textContent?.trim()).toBe("84%"));
        expect(navStatus()).toHaveClass("is-ask");
      }

      const claude = usage().getByRole("region", { name: "Claude" });
      expect(claude).toHaveTextContent("Owner · Max 20x");
      expect(claude).toHaveTextContent("Coordinator · Max 5x");
      expect(claude).toHaveTextContent("Shared proxy logins");
      expect(claude).toHaveTextContent("This worker");

      const agy = usage().getByRole("region", { name: "Antigravity" });
      expect(agy).toHaveTextContent("Gemini Models");
      expect(agy).toHaveTextContent("Claude and GPT models");
      expect(agy).toHaveTextContent("Gemini 4 Neon");

      const codex = usage().getByRole("region", { name: "Codex" });
      expect(codex).toHaveTextContent("Pro plan · Unlimited credits");

      const omp = usage().getByRole("region", { name: "omp" });
      expect(omp).toHaveTextContent("Claude (Max) · 5-hour");

      const shares = usage().getByRole("region", { name: "Shared logins" });
      expect(shares).toHaveTextContent("Ana · garden");
      expect(shares).toHaveTextContent("73%");
      expect(shares).toHaveTextContent("groceries");
      expect(shares).toHaveTextContent("Milo");

      const consumers = usage().getByRole("region", { name: "Top consumers" });
      expect(consumers).toHaveTextContent("Build usage plugin");
      expect(consumers).toHaveTextContent("Team: Master");
      expect(consumers).toHaveTextContent("Billing reconciliation");

      const shareHeaders = all(".ui-table th", shares).map((el) => el.textContent?.trim());
      if (narrow) {
        expect(shareHeaders).toEqual(["Person / Target", "Tokens", "Share"]);
      } else {
        expect(shareHeaders).toEqual(["Person / Target", "Login", "State", "Reqs", "Tokens", "Share", "Last used"]);
      }

      const topRow = all(".ui-row", consumers).find((el) => el.textContent?.includes("Build usage plugin"));
      expect(topRow).toBeDefined();
      await user.click(topRow!);
      await waitFor(() => expect(window.location.hash).toBe("#/topic/t1"));
    });

    test(`filters providers and searches agents (${size.name})`, async () => {
      const { user } = await openUsage(size.width, size.height);

      if (narrow) {
        await user.click(usage().getByRole("button", { name: "Filter" }));
        const filter = () => within(screen.getByRole("dialog", { name: "Filter" }));
        await user.click(await waitFor(() => filter().getByRole("button", { name: "Claude Claude" })));
        await user.click(filter().getByRole("button", { name: "Close" }));
      } else {
        await user.click(within(usage().getByRole("toolbar", { name: "Filters" })).getByRole("button", { name: "Claude Claude" }));
      }

      await waitFor(() => expect(usage().queryByRole("region", { name: "Antigravity" })).toBeNull());
      expect(usage().getByRole("region", { name: "Claude" })).toBeInTheDocument();

      // Clear provider filter then search by project/model name.
      if (narrow) {
        await user.click(usage().getByRole("button", { name: "Filter" }));
        const filter = () => within(screen.getByRole("dialog", { name: "Filter" }));
        await user.click(await waitFor(() => filter().getByRole("button", { name: "Claude Claude" })));
        await user.click(filter().getByRole("button", { name: "Close" }));
      } else {
        await user.click(within(usage().getByRole("toolbar", { name: "Filters" })).getByRole("button", { name: "Claude Claude" }));
      }

      await user.type(usage().getByRole("searchbox", { name: "Search agents, projects, accounts" }), "Billing");
      await waitFor(() => expect(all(".ui-row", usage().getByRole("region", { name: "vendetta" }))).toHaveLength(0));
      expect(within(usage().getByRole("region", { name: "vendetta" })).queryByText("Fix HUD resize")).toBeNull();
      expect(usage().getByRole("region", { name: "billing" })).toHaveTextContent("Billing reconciliation");
    });

    if (!narrow) {
      test("refresh sends ui_action and patches the header, empty variant shows empty notice, and turning off removes nav", async () => {
        const { user } = await openUsage(size.width, size.height);

        await user.click(usage().getByRole("button", { name: "Refresh" }));
        await waitFor(() => expect(toast().textContent?.trim()).toBe("Refreshing"));
        await waitFor(async () => expect((await usageActions()).map((a) => a.node)).toContain("refresh"));
        await waitFor(() => expect(usageEl()).toHaveTextContent("Updated just now"));

        await mock("/usage?variant=empty");
        await waitFor(() => expect(usage().getByText("No agent usage recorded today")).toBeInTheDocument());
        await waitFor(() => expect(navItem().querySelector(".nav-item__status")).toBeNull());

        await mock("/usage?on=0");
        await waitFor(() => expect(all(".sidebar .nav-item").filter((el) => el.textContent?.includes("Usage"))).toHaveLength(0));
      });
    }
  });
}
