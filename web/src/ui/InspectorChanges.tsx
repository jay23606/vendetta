// The inspector's Changes tab: the reviewable changes of the chat's agent, and a
// manager's team's, as the diff plugin's pages for them list them. A change opens
// in place as the plugin's own page: its views (revisions, Uncommitted), line
// comments, and Send to agent.
import { ChevronLeft } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type { UiNode, UiPage } from "../kit/ui";
import { pageKey } from "../model/slices/ui";
import { store, useApp } from "../model/store";
import { Button } from "./common";
import { PluginScreen, toneClass } from "./plugin/PluginPage";

/** The plugin whose chat menu opens a chat's changes. */
const PLUGIN = "diff";
export interface ChangeRow {
  /** The change's page, which a click opens. */
  page: string;
  title: string;
  state?: { text: string; tone?: unknown };
  counts?: string;
}

/**
 * The change rows of the plugin's list pages, in their order, once each: a
 * `row` opening a `change-` page, its state the toned span after the branch
 * and its counts the `+N −M` one.
 */
export function changeRows(pages: (UiPage | undefined)[]): ChangeRow[] {
  const rows: ChangeRow[] = [];
  const seen = new Set<string>();
  for (const page of pages) {
    if (!page) continue;
    const walk = (key: string, depth: number) => {
      const node: UiNode | undefined = page.nodes[key];
      if (!node || depth > 16) return;
      const on = node.on as { page?: unknown } | undefined;
      if (node.kind === "row" && typeof on?.page === "string" && on.page.startsWith("change-")) {
        if (seen.has(on.page)) return;
        seen.add(on.page);
        const spans = Array.isArray(node.spans) ? (node.spans as Record<string, unknown>[]).filter((s) => s && typeof s === "object") : [];
        const state = spans.find((s) => typeof s.text === "string" && s.tone !== undefined && s.tone !== "ask" && !s.faint);
        const counts = spans.find((s) => s.mono === true && typeof s.text === "string" && s.text.startsWith("+"));
        rows.push({
          page: on.page,
          title: typeof node.title === "string" ? node.title : on.page,
          ...(state ? { state: { text: state.text as string, tone: state.tone } } : {}),
          ...(counts ? { counts: counts.text as string } : {}),
        });
        return;
      }
      for (const child of node.children ?? []) walk(child, depth + 1);
    };
    walk(page.root, 0);
  }
  return rows;
}

/** The chat's change rows, and the plugin's page for its own work: none while no plugin offers them. */
export function useChangeRows(topic: string, manager: boolean): { rows: ChangeRow[]; own?: string } {
  const menu = useApp((s) => s.uiSlots.find((c) => c.slot === "chat_menu" && c.plugin === PLUGIN && "action" in c.on));
  const online = useApp((s) => s.link.kind === "online");
  const menuId = menu?.id;
  // The plugin names the chat's page (`agent-HASH`, from its conversation's key); a manager's team page shares the hash.
  const [agentPage, setAgentPage] = useState<{ topic: string; page: string }>();
  useEffect(() => {
    if (!menuId || !online) return;
    let live = true;
    void store.uiAction(PLUGIN, menuId, { context: { topic }, inline: true, follow: false }).then((outcome) => {
      if (!live || outcome.kind !== "done") return;
      const page = (outcome.value as { on?: { page?: unknown } } | undefined)?.on?.page;
      if (typeof page === "string" && page.startsWith("agent-")) setAgentPage({ topic, page });
    });
    return () => {
      live = false;
    };
  }, [topic, menuId, online]);
  const own = agentPage?.topic === topic ? agentPage.page : undefined;
  const pages = useMemo(() => (own ? [own, ...(manager ? [`team-${own.slice("agent-".length)}`] : [])] : []), [own, manager]);
  const pagesKey = pages.join(" ");
  useEffect(() => {
    if (!pagesKey) return;
    const list = pagesKey.split(" ");
    for (const page of list) store.openUiPage(PLUGIN, page);
    return () => {
      for (const page of list) store.closeUiPage(PLUGIN, page);
    };
  }, [pagesKey]);
  const uiPages = useApp((s) => s.uiPages);
  const rows = useMemo(() => changeRows(pages.map((page) => uiPages.get(pageKey(PLUGIN, page))?.data)), [uiPages, pages]);
  return { rows, own };
}

/** The Changes tab: the change rows, each opening in place; a lone change opens at once. */
export function ChangesPane({ rows }: { rows: ChangeRow[] }) {
  const [chosen, setChosen] = useState<string>();
  const page = rows.find((r) => r.page === chosen)?.page ?? (rows.length === 1 ? rows[0].page : undefined);
  if (!rows.length) return <p className="changes-none muted small">No changes yet. What the agent commits or leaves uncommitted shows here.</p>;
  if (page) {
    return (
      <div className="changes-pane">
        {rows.length > 1 && (
          <Button variant="ghost" size="sm" className="changes-pane__all" icon={<ChevronLeft size={14} />} onClick={() => setChosen(undefined)}>
            All {rows.length} changes
          </Button>
        )}
        <PluginScreen plugin={PLUGIN} page={page} narrow embedded label="Changes" />
      </div>
    );
  }
  return (
    <ul className="inspector__changes">
      {rows.map((row) => (
        <li key={row.page}>
          <button type="button" onClick={() => setChosen(row.page)}>
            <span className="inspector__change-title">{row.title}</span>
            <span className="inspector__change-meta small">
              {row.state && <span className={toneClass(row.state.tone) ?? "muted"}>{row.state.text}</span>}
              {row.counts && <span className="num muted">{row.counts}</span>}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}
