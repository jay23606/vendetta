// Root, DiffHost, Children, and Node kind dispatcher for PluginPage.
import { useMemo } from "react";
import { type UiNode, type UiPage, readOf } from "../../../kit/ui";
import { store } from "../../../model/store";
import { Empty, cx } from "../../common";
import { DiffFileNode, DiffHostProvider, type DiffHost, FileTreeNode, OpenFilesProvider, PageMarks, ThreadNode } from "../Diff";
import { MeterView, SparklineView, TableView } from "../Figures";
import { FilterBar } from "../filters";
import { PagePreview } from "../PagePreview";
import { UsagePart } from "../UsagePart";
import { shown, shownChildren, text, toneClass, readPreview, usePage } from "./context";
import { PickerNode, SegmentedNode, ToggleRow } from "./Controls";
import { AgentNode, LaneColumn, LanesNode } from "./Lanes";
import { ListNode, NoticeNode, RowNode } from "./RowsAndNotices";
import { ButtonNode, HeaderNode, SectionNode, StackNode, TabsNode, TextNode, mediaOf } from "./SectionsAndLayout";

/** Up to this many lines on a page, every hunk draws at once; past it, each as it nears the screen. */
const EAGER_LINES = 2000;

/** How many lines a page's hunks hold. */
const linesOn = (page: UiPage) => Object.values(page.nodes).reduce((n, node) => n + (node.kind === "diff_hunk" && Array.isArray(node.lines) ? node.lines.length : 0), 0);

/** What the diff elements need of the page, and the page's mark drafts and their tray. */
export function DiffHost({ split, children }: { split: boolean; children: React.ReactNode }) {
  const c = usePage();
  const eager = useMemo(() => linesOn(c.page) <= EAGER_LINES, [c.page]);
  const host = useMemo<DiffHost>(
    () => ({
      plugin: c.plugin,
      pageId: c.pageId,
      page: c.page,
      split,
      eager,
      shows: (key) => shown(c, key),
      open: (key) => {
        const on = readOf(c.page.nodes[key]).on;
        if (on) c.follow(on, key);
      },
      act: async (key, item) => (await store.uiAction(c.plugin, key, { page: c.pageId, item })).kind === "done",
    }),
    [c, split, eager],
  );
  return (
    <DiffHostProvider value={host}>
      <OpenFilesProvider key={`${c.plugin}/${c.pageId}`}>
        <PageMarks plugin={c.plugin} pageId={c.pageId} page={c.page}>
          {children}
        </PageMarks>
      </OpenFilesProvider>
    </DiffHostProvider>
  );
}

/**
 * The root: a column stack's children straight in the screen, which lays them
 * out. A page without lanes scrolls as one, its file headers sticking to its top.
 */
export function Root() {
  const c = usePage();
  const root = shown(c, c.page.root);
  const body = root?.kind === "stack" && root.axis !== "row" && !root.style ? <Children node={root} /> : <Node k={c.page.root} />;
  if (c.lanes.length || c.vis.lanes) return body;
  return <div className="ui-scroll">{body}</div>;
}

export function Children({ node, field = "children" }: { node: UiNode; field?: "children" | "footer" | "trailing" }) {
  const c = usePage();
  return (
    <>
      {shownChildren(c, node, field).map((k) => (
        <Node key={k} k={k} />
      ))}
    </>
  );
}

export function Node({ k }: { k: string }) {
  const c = usePage();
  const node = shown(c, k);
  if (!node) return null;
  switch (node.kind) {
    case "stack":
      return <StackNode node={node} />;
    case "lanes":
      return <LanesNode k={k} node={node} />;
    case "lane":
      return <LaneColumn k={k} node={node} />;
    case "list":
      return <ListNode node={node} />;
    case "grid": {
      // A grid whose cells all fail the filter draws nothing, as an empty list does.
      const cells = shownChildren(c, node);
      if (!cells.length) return null;
      // Tiles that show themselves are a gallery: cards, several across, two on a phone.
      if (cells.some((cell) => readPreview(mediaOf(c.page, c.page.nodes[cell])))) {
        return (
          <div className="ui-grid ui-gallery">
            <Children node={node} />
          </div>
        );
      }
      return (
        <div className="ui-grid" style={{ gridTemplateColumns: `repeat(auto-fill, minmax(min(100%, ${Number(node.min_width) || 30}ch), 1fr))` }}>
          <Children node={node} />
        </div>
      );
    }
    case "page_preview": {
      const preview = readPreview(node);
      return preview ? <PagePreview node={preview} label={text(node.label)} className="ui-shot" /> : null;
    }
    case "sections":
      return (
        <div className="ui-sections">
          <Children node={node} />
        </div>
      );
    case "section":
      return <SectionNode k={k} node={node} />;
    case "tabs":
      return <TabsNode node={node} />;
    case "tab":
      return <Children node={node} />;
    case "header":
      return <HeaderNode node={node} />;
    case "text":
      return <TextNode node={node} />;
    case "badge":
      return <span className={cx("ui-badge num", toneClass(node.tone))}>{node.count !== undefined ? String(node.count) : text(node.text)}</span>;
    case "button":
      return <ButtonNode k={k} node={node} />;
    case "row":
      return <RowNode k={k} node={node} />;
    case "notice":
      return <NoticeNode k={k} node={node} />;
    case "filter_bar":
      // Narrow, the header's Filter button opens it in a sheet.
      return c.narrow ? null : <FilterBar facets={c.facets} filter={c.filter} onChange={c.setFilter} />;
    case "empty":
      return <Empty title={text(node.title)}>{text(node.text) || undefined}</Empty>;
    case "agent":
      return <AgentNode k={k} node={node} />;
    case "usage":
      return <UsagePart />;
    case "segmented":
      return <SegmentedNode k={k} node={node} />;
    case "picker":
      return <PickerNode k={k} node={node} />;
    case "file_tree":
      return <FileTreeNode node={node} />;
    case "diff_file":
      return <DiffFileNode k={k} node={node} />;
    case "thread":
      // Drawn by its file, under its line; one elsewhere stands where it is.
      return <ThreadNode node={node} />;
    case "toggle_row":
      return <ToggleRow k={k} node={node} />;
    case "meter":
      return <MeterView node={node} />;
    case "sparkline":
      return <SparklineView node={node} />;
    case "table":
      return <TableView node={node} narrow={c.narrow} />;
    default:
      return null;
  }
}
