// Root, DiffHost, Children, and Node kind dispatcher for PluginPage.
import { useMemo, useState } from "react";
import { type UiNode, type UiPage, readOf } from "../../../kit/ui";
import { readLocal, writeLocal } from "../../../model/storage";
import { store } from "../../../model/store";
import { Empty, cx } from "../../common";
import { DiffFileNode, DiffHostProvider, type DiffHost, FileTreeNode, OpenFilesProvider, PageMarks, ThreadNode } from "../Diff";
import { MeterView, SparklineView, TableView } from "../Figures";
import { FilterBar } from "../filters";
import { PagePreview } from "../PagePreview";
import { UsagePart } from "../UsagePart";
import { Place, shown, shownChildren, text, toneClass, readPreview, usePage } from "./context";
import { PickerNode, SegmentedNode, ToggleRow } from "./Controls";
import { AgentNode, LaneColumn, LanesNode } from "./Lanes";
import { ListNode, NoticeNode, RowNode } from "./RowsAndNotices";
import { ButtonNode, HeaderNode, SectionNode, StackNode, TabsNode, TextNode, mediaOf } from "./SectionsAndLayout";

/** Up to this many lines on a page, every hunk draws at once; past it, each as it nears the screen. */
const EAGER_LINES = 2000;

/** How many lines a page's hunks hold. */
const linesOn = (page: UiPage) => Object.values(page.nodes).reduce((n, node) => n + (node.kind === "diff_hunk" && Array.isArray(node.lines) ? node.lines.length : 0), 0);

/** What is drawn in a grid is a tile. */
const TILE = { tile: true };

/** Whether long lines of a diff wrap, on this device. */
const WRAP_KEY = "diffWrap";

/** What the diff elements need of the page, and the page's mark drafts and their tray. */
export function DiffHost({ split, children }: { split: boolean; children: React.ReactNode }) {
  const c = usePage();
  const eager = useMemo(() => linesOn(c.page) <= EAGER_LINES, [c.page]);
  const [wrap, setWrap] = useState(() => readLocal<unknown>(WRAP_KEY, true) !== false);
  const finger = c.narrow && !c.embedded;
  const host = useMemo<DiffHost>(
    () => ({
      plugin: c.plugin,
      pageId: c.pageId,
      page: c.page,
      split,
      eager,
      finger,
      wrap,
      setWrap: (next) => {
        setWrap(next);
        writeLocal(WRAP_KEY, next ? null : false);
      },
      shows: (key) => shown(c, key),
      open: (key) => {
        const on = readOf(c.page.nodes[key]).on;
        if (on) c.follow(on, key);
      },
      act: async (key, item) => (await store.uiAction(c.plugin, key, { page: c.pageId, item })).kind === "done",
    }),
    [c, split, eager, finger, wrap],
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

/** How wide a page's content runs: a change's files take all there is, figures and tiles a broad column, words and rows the column a chat has. */
function widthOf(page: UiPage): string | undefined {
  const kinds = new Set(Object.values(page.nodes).map((node) => node.kind));
  if (kinds.has("diff_file") || kinds.has("file_tree")) return undefined;
  return ["grid", "table", "meter", "sparkline"].some((kind) => kinds.has(kind)) ? "is-broad" : "is-column";
}

/**
 * The root: a column stack's children straight in the screen, which lays them
 * out. A page without lanes scrolls as one beneath its title bar, its file
 * headers sticking to the top.
 */
export function Root() {
  const c = usePage();
  const root = shown(c, c.page.root);
  const spread = root?.kind === "stack" && root.axis !== "row" && !root.style;
  const width = useMemo(() => widthOf(c.page), [c.page]);
  if (c.lanes.length || c.vis.lanes) return spread ? <Children node={root} /> : <Node k={c.page.root} />;
  if (!spread) return <div className={cx("ui-scroll", width)}><Node k={c.page.root} /></div>;
  const keys = shownChildren(c, root);
  const kind = (k: string | undefined) => (k === undefined ? undefined : c.page.nodes[k]?.kind);
  const head = kind(keys[0]) === "header" ? keys.shift() : undefined;
  const body: React.ReactNode[] = [];
  for (let i = 0; i < keys.length; i++) {
    // A change's views and the revision they are of share a line where there is room.
    if (kind(keys[i]) === "segmented" && kind(keys[i + 1]) === "picker") {
      body.push(
        <div key={keys[i]} className="ui-views">
          <Node k={keys[i]} />
          <Node k={keys[++i]} />
        </div>,
      );
    } else body.push(<Node key={keys[i]} k={keys[i]} />);
  }
  return (
    <>
      {head && <Node k={head} />}
      <div className={cx("ui-scroll", width)}>{body}</div>
    </>
  );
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
            <Place.Provider value={TILE}>
              <Children node={node} />
            </Place.Provider>
          </div>
        );
      }
      return (
        <div className="ui-grid" style={{ gridTemplateColumns: `repeat(auto-fill, minmax(min(100%, ${Number(node.min_width) || 30}ch), 1fr))` }}>
          <Place.Provider value={TILE}>
            <Children node={node} />
          </Place.Provider>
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
