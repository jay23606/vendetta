// The usage plugin's Usage page against the fixture snapshots: nav badge and
// status, one login card per account/provider with window meters, meter-only
// warning tone, Refresh, empty state, and absence of removed sections.
import { describe, expect, test } from "vitest";
import { all, mock, openApp, screen, waitFor, within } from "../test/app";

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
  await waitFor(() => usage().getByRole("region", { name: "Claude · Owner · Max 20x" }));
  return app;
}

for (const size of [
  { name: "wide", width: 1600, height: 1000 },
  { name: "narrow", width: 390, height: 844 },
]) {
  describe(size.name, () => {
    const narrow = size.name === "narrow";

    test(`shows one card per login with window meters (${size.name})`, async () => {
      await openUsage(size.width, size.height);

      if (!narrow) {
        await waitFor(() => expect(navStatus().textContent?.trim()).toBe("84%"));
        expect(navStatus()).toHaveClass("is-ask");
      }

      const cards = all(".ui-grid > .ui-section.is-card", usageEl());
      expect(cards).toHaveLength(5);

      const owner = usage().getByRole("region", { name: "Claude · Owner · Max 20x" });
      expect(owner).not.toHaveClass("is-ask");
      expect(owner).toHaveTextContent("Claude Code, omp");
      expect(owner).toHaveTextContent("5-hour");
      expect(owner).toHaveTextContent("42%");
      expect(owner).toHaveTextContent("Weekly");
      expect(owner).toHaveTextContent("68%");
      expect(owner).toHaveTextContent("Weekly · Opus");
      expect(owner).toHaveTextContent("31%");

      const coordinator = usage().getByRole("region", { name: "Claude · Coordinator · Max 5x" });
      expect(coordinator).not.toHaveClass("is-ask");
      expect(coordinator).toHaveTextContent("Claude Code");
      expect(coordinator).toHaveTextContent("5-hour");
      expect(coordinator).toHaveTextContent("84%");
      const warnMeters = all(".ui-meter.is-ask", coordinator);
      expect(warnMeters).toHaveLength(1);
      expect(warnMeters[0]).toHaveTextContent("84%");

      const agy = usage().getByRole("region", { name: "Antigravity" });
      expect(agy.querySelector(".ui-text.is-caption")).toBeNull();
      expect(agy).toHaveTextContent("Gemini Models · 5-hour");
      expect(agy).toHaveTextContent("Claude and GPT models · Weekly");

      const codex = usage().getByRole("region", { name: "Codex · Pro" });
      expect(codex.querySelector(".ui-text.is-caption")).toBeNull();
      expect(codex).toHaveTextContent("22%");
      expect(codex).toHaveTextContent("38%");

      const omp = usage().getByRole("region", { name: "OpenAI" });
      expect(omp).toHaveTextContent("omp");
      expect(omp).toHaveTextContent("Monthly");
      expect(omp).toHaveTextContent("19%");

      expect(usageEl()).toHaveTextContent("As of 10:00");
      expect(usageEl()).not.toHaveTextContent("Shared logins");
      expect(usageEl()).not.toHaveTextContent("Top consumers");
      expect(usageEl()).not.toHaveTextContent("tokens today");
      expect(usage().queryByRole("toolbar")).toBeNull();
      expect(usage().queryByRole("searchbox")).toBeNull();
    });

    if (!narrow) {
      test("refresh sends ui_action and patches the header, empty variant shows empty notice, and turning off removes nav", async () => {
        const { user } = await openUsage(size.width, size.height);

        await user.click(usage().getByRole("button", { name: "Refresh" }));
        await waitFor(() => expect(toast().textContent?.trim()).toBe("Refreshing"));
        await waitFor(async () => expect((await usageActions()).map((a) => a.node)).toContain("refresh"));
        await waitFor(() => expect(usageEl()).toHaveTextContent("Updated just now"));

        await mock("/usage?variant=empty");
        await waitFor(() => expect(usage().getByText("No usage recorded yet")).toBeInTheDocument());
        await waitFor(() => expect(navItem().querySelector(".nav-item__status")).toBeNull());

        await mock("/usage?on=0");
        await waitFor(() => expect(all(".sidebar .nav-item").filter((el) => el.textContent?.includes("Usage"))).toHaveLength(0));
      });
    }
  });
}
