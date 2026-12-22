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
import { RowWords, spansOf } from "./plugin/page/RowsAndNotices";
import { PluginScreen } from "./plugin/PluginPage";

/** The plugin whose chat menu opens a chat's changes. */
const PLUGIN = "diff";
export interface ChangeRow {
  /** The change's page, which a click opens. */
  page: string;
  title: string;
  /** Its row as the plugin lists it. */
  node: UiNode;
}

/** The change rows of the plugin's list pages, in their order, once each: a `row` opening a `change-` page. */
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
        rows.push({ page: on.page, title: typeof node.title === "string" ? node.title : on.page, node });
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

/** The Changes tab: the change rows, each opening in place; a lone change opens at once. `own` is the chat's title, which its own changes needn't repeat. */
export function ChangesPane({ rows, own }: { rows: ChangeRow[]; own?: string }) {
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
          <button type="button" className="ui-row" onClick={() => setChosen(row.page)}>
            <span className="ui-row__body">
              <RowWords title={row.title} spans={spansOf(row.node).filter((s) => !own || s.text !== own)} />
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}
