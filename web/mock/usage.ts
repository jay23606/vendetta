// The mock's `usage` plugin, backed by the snapshots `vendetta-usage` checks
// and writes (`tests/fixtures/usage-*.json`). `/usage?on=1|0&variant=full|empty`
// turns the plugin on/off or switches between the rich sample and empty state.

import { readFileSync } from "node:fs";
import type { J } from "./base";

const FIXTURES = new URL("../../tests/fixtures/", import.meta.url);
const readFixture = (name: string): J => JSON.parse(readFileSync(new URL(name, FIXTURES), "utf8"));

const NAV_FIXTURE = readFixture("usage-nav.json");
const FULL_FIXTURE = readFixture("usage-page.json");
const EMPTY_FIXTURE = readFixture("usage-page-empty.json");

export type UsageVariant = "full" | "empty";

export const usageWorld = {
  on: false,
  variant: "full" as UsageVariant,
  refreshed: false,
};

export const usageHooks = { changed: () => {} };

export function resetUsage() {
  usageWorld.on = false;
  usageWorld.variant = "full";
  usageWorld.refreshed = false;
}

function cloneNode(node: J): J {
  return structuredClone(node);
}

export function usageContributions(): J[] {
  if (!usageWorld.on) return [];
  const nav = structuredClone(NAV_FIXTURE);
  if (usageWorld.variant === "empty") delete nav.status;
  return [{ plugin: "usage", ...nav }];
}

export function usagePage(page: string): { title: string; root: string; nodes: Record<string, J> } | undefined {
  if (!usageWorld.on || page !== "usage") return undefined;
  const fixture = usageWorld.variant === "empty" ? EMPTY_FIXTURE : FULL_FIXTURE;
  const nodes: Record<string, J> = {};
  for (const [k, node] of Object.entries(fixture.nodes as Record<string, J>)) {
    nodes[k] = cloneNode(node);
  }
  if (usageWorld.refreshed && nodes.head && typeof nodes.head.subtitle === "string") {
    nodes.head.subtitle = nodes.head.subtitle.replace(/^As of .+/, "Updated just now");
  }
  return {
    title: fixture.title,
    root: fixture.root,
    nodes,
  };
}

/** `ui_action`: Refresh. */
export function usageAction(frame: J): J {
  if (frame.page === "usage" && frame.node === "refresh") {
    usageWorld.refreshed = true;
    usageHooks.changed();
    return { ok: true, notice: "Refreshing" };
  }
  return { ok: false, message: "No such action" };
}

/** `/usage?on=1|0&variant=full|empty&refresh=1|0` switches the Usage fixture in tests. */
export function usageRoute(url: URL): boolean {
  if (url.pathname !== "/usage") return false;
  const on = url.searchParams.get("on");
  if (on !== null) usageWorld.on = on === "1";
  const variant = url.searchParams.get("variant");
  if (variant === "full" || variant === "empty") usageWorld.variant = variant;
  const refresh = url.searchParams.get("refresh");
  if (refresh !== null) usageWorld.refreshed = refresh === "1";
  return true;
}
