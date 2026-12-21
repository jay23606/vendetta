// Spans, rows, row actions, notices, and lists for PluginPage.
import { MoreHorizontal } from "lucide-react";
import { memo, useContext, useState } from "react";
import { taskDue, when } from "../../../kit/overview";
import { type NodeAction, type UiNode, type UiOn, nodeActions, readOf } from "../../../kit/ui";
import { targetOf } from "../../../model/slices/ui";
import { routePath } from "../../../model/store";
import { Menu, type MenuItem, ProjectBar, cx, useMenu } from "../../common";
import { AskDialog } from "../Ask";
import { UiIcon } from "../icons";
import { Age, useNow } from "../motion";
import { PagePreview } from "../PagePreview";
import { type PageContext, Place, openingAs, readPreview, shownChildren, text, toneClass, usePage } from "./context";
import { Children, Node } from "./Node";
import { mediaOf } from "./SectionsAndLayout";

/** A time the app words and keeps current: a run's time, a task's due, or an age. */
function TimeSpan({ span }: { span: Record<string, unknown> }) {
  const now = useNow();
  const ms = Number(span.time);
  const zone = text(span.zone) || undefined;
  if (span.style === "age") return <Age ms={ms} className={cx("ui-time", toneClass(span.tone))} />;
  // A due time in the alarm's tone is past its deadline: it says so, as the tasks do.
  const words = span.style === "due" ? taskDue({ id: "", title: "", all_day: span.all_day === true, deadline: false, overdue: span.tone === "alarm", due_ms: ms }, zone, now) : when(ms, now, zone).split(" · ")[0];
  return <span className={cx("num", toneClass(span.tone))}>{words}</span>;
}

export function Span({ span, strip }: { span: Record<string, unknown>; strip: boolean }) {
  if (span.time !== undefined) return <TimeSpan span={span} />;
  return <span className={cx(span.faint === true && (strip ? "dash-strip__faint" : "ui-faint"), span.mono === true && "num", toneClass(span.tone))}>{text(span.text)}</span>;
}

export const spansOf = (node: UiNode): Record<string, unknown>[] => (Array.isArray(node.spans) ? node.spans.filter((s): s is Record<string, unknown> => !!s && typeof s === "object") : []);

/** An `on` as a link where it opens an app page by address. */
function hrefOf(plugin: string, on: UiOn | undefined): string | undefined {
  const target = on ? targetOf(plugin, on) : undefined;
  return target?.kind === "route" ? `#/${routePath(target.route)}` : undefined;
}

export function RowNode({ k, node }: { k: string; node: UiNode }) {
  const c = usePage();
  const place = useContext(Place);
  const media = mediaOf(c.page, node);
  return <RowView k={k} node={node} media={media} rows={place.rows} plugin={c.plugin} follow={c.follow} />;
}

/** A row with its own `actions`: the row opens what it opens; a trailing button, or a right-click, opens the menu of its actions. */
function RowWithActions({ k, node, actions, follow, children }: { k: string; node: UiNode; actions: NodeAction[]; follow: PageContext["follow"]; children: React.ReactElement }) {
  const menu = useMenu();
  const title = text(node.title) || text(node.kicker);
  const [asking, setAsking] = useState<NodeAction>();
  const items: MenuItem[] = actions.map((a) => ({ label: a.label, icon: a.icon ? <UiIcon icon={a.icon} size={15} /> : undefined, onSelect: () => (a.ask ? setAsking(a) : follow(a.on, k, a.item)) }));
  return (
    <div className="ui-row ui-row--actions" onContextMenu={menu.fromContext}>
      {children}
      <button type="button" className="icon-button ui-row__more" onClick={menu.fromButton} aria-label={title ? `Actions for ${title}` : "Actions"} aria-haspopup="menu" title="Actions">
        <MoreHorizontal size={16} />
      </button>
      {menu.at && <Menu items={items} at={menu.at} onClose={menu.close} title={title || undefined} />}
      {asking?.ask && <AskDialog ask={asking.ask} title={asking.label} onClose={() => setAsking(undefined)} onChoose={(choice, fields) => follow(choice.on!, k, asking.item, choice.index, false, fields)} />}
    </div>
  );
}

/** A row draws again only when its node or where it is changes: a long list's patch redraws only what it touched. */
const RowView = memo(function RowView({ k, node, media, rows, plugin, follow }: { k: string; node: UiNode; media?: UiNode; rows?: "strip" | "list" | "notices"; plugin: string; follow: PageContext["follow"] }) {
  const on = readOf(node).on;
  const spans = spansOf(node);
  const project = node.project && typeof node.project === "object" ? text((node.project as Record<string, unknown>).name) : "";
  const click = on
    ? () => {
        openingAs(plugin, on, text(node.title));
        follow(on, k);
      }
    : undefined;
  const place = { rows };
  if (place.rows === "strip") {
    return (
      <button type="button" className="dash-strip__part" onClick={click} disabled={!click} aria-label={text(node.label) || undefined}>
        {text(node.kicker) && <span className="dash-strip__label">{text(node.kicker)}</span>}
        {text(node.title) && <span className="dash-strip__item">{text(node.title)}</span>}
        {spans.map((s, i) => (
          <Span key={i} span={s} strip />
        ))}
      </button>
    );
  }
  if (place.rows === "list") {
    // The first part leads in its own column, the row's tone on it; the title and the rest follow.
    const [lead, ...rest] = spans;
    const inner = (
      <>
        <span className={cx("num dash-coming__when", toneClass(node.tone))}>{lead && <Span span={lead} strip={false} />}</span>
        <span className="dash-coming__what">
          {text(node.title)}
          {rest.map((s, i) => (
            <Span key={i} span={s} strip={false} />
          ))}
          {project && <span className="dash-strip__faint"> · {project}</span>}
        </span>
      </>
    );
    const href = hrefOf(plugin, on);
    return (
      <li>
        {href ? (
          <a href={href}>{inner}</a>
        ) : click ? (
          <a href="#" onClick={(e) => (e.preventDefault(), click())}>
            {inner}
          </a>
        ) : (
          <a>{inner}</a>
        )}
      </li>
    );
  }
  const icon = node.icon && typeof node.icon === "object" ? (node.icon as { symbol?: string }) : typeof node.icon === "string" ? node.icon : undefined;
  const preview = readPreview(media);
  const inner = (
    <>
      {/* The app as it looks, on top of its card; its icon if it cannot be drawn. */}
      {preview && (
        <PagePreview
          node={preview}
          label={text(media?.label)}
          className="ui-row__media"
          fallback={
            icon && (
              <span className="ui-row__media-icon">
                <UiIcon icon={icon} size={28} />
              </span>
            )
          }
        />
      )}
      {/* An icon leads the row in the project bar's place; the project's name stays on its line. */}
      {project && !icon && <ProjectBar project={project} small />}
      {icon && (
        <span className={cx("ui-row__icon", toneClass(node.tone))}>
          <UiIcon icon={icon} size={18} />
        </span>
      )}
      <span className="ui-row__body">
        {text(node.kicker) && <span className={cx("ui-row__kicker", toneClass(node.tone))}>{text(node.kicker)}</span>}
        <span className="ui-row__line">
          {text(node.title) && <span className="ui-row__title">{text(node.title)}</span>}
          {(spans.length > 0 || project) && (
            <span className="ui-row__spans">
              {/* The project's name leads the row's line, by its colour's mark. */}
              {project && <Span span={{ text: project }} strip={false} />}
              {spans.map((s, i) => (
                <Span key={i} span={s} strip={false} />
              ))}
            </span>
          )}
        </span>
        {text(node.text) && <span className="ui-row__text">{text(node.text)}</span>}
      </span>
    </>
  );
  const actions = nodeActions(node);
  const cls = cx(actions.length ? "ui-row__main" : "ui-row", preview && "ui-row--card");
  const main =
    on && "url" in on ? (
      <a className={cls} href={on.url} target="_blank" rel="noopener noreferrer">
        {inner}
      </a>
    ) : click ? (
      <button type="button" className={cls} onClick={click}>
        {inner}
      </button>
    ) : (
      <div className={cls}>{inner}</div>
    );
  return actions.length ? (
    <RowWithActions k={k} node={node} actions={actions} follow={follow}>
      {main}
    </RowWithActions>
  ) : (
    main
  );
});

export function NoticeNode({ k, node }: { k: string; node: UiNode }) {
  const c = usePage();
  const place = useContext(Place);
  // In a list of notices, a line of it; on its own, a paragraph whose text wraps.
  const alone = place.rows !== "notices";
  const on = readOf(node).on;
  const href = hrefOf(c.plugin, on);
  const project = node.project && typeof node.project === "object" ? text((node.project as Record<string, unknown>).name) : "";
  const inner = (
    <>
      <span className={cx("dash-notice__kicker", toneClass(node.tone))}>{text(node.kicker)}</span>
      <span className="dash-notice__text">{text(node.text)}</span>
      {project && (
        <span className="dash-notice__meta">
          <ProjectBar project={project} small />
          {project}
        </span>
      )}
    </>
  );
  const className = cx("dash-notice", alone && "is-alone");
  const item = href ? (
    <a className={className} href={href}>
      {inner}
    </a>
  ) : on ? (
    <button type="button" className={className} onClick={() => c.follow(on, k)}>
      {inner}
    </button>
  ) : (
    <div className={className} role={alone ? "note" : undefined}>
      {inner}
    </div>
  );
  return alone ? item : <li>{item}</li>;
}

export function ListNode({ node }: { node: UiNode }) {
  const c = usePage();
  const place = useContext(Place);
  const keys = shownChildren(c, node);
  const title = text(node.title);
  if (!keys.length && !text(node.empty)) return null;
  // Notices are a list of their own, as the screens' notices are.
  if (node.style === "notices" || (keys.length && keys.every((k) => c.page.nodes[k].kind === "notice"))) {
    if (!keys.length) return null;
    return (
      <ul className="dash-notices" aria-label={title || "Notices"}>
        <Place.Provider value={{ ...place, rows: "notices" }}>
          <Children node={node} />
        </Place.Provider>
      </ul>
    );
  }
  // Outside a lane, rows are full rows under the list's title.
  if (!place.lane) {
    return (
      <section className="ui-list" aria-label={title || undefined}>
        {title && <h2 className="ui-section__title">{title}</h2>}
        {keys.length ? <Children node={node} /> : text(node.empty) && <p className="ui-list__empty">{text(node.empty)}</p>}
      </section>
    );
  }
  return (
    <section className="dash-coming" aria-label={title || undefined}>
      {title && <h2>{title}</h2>}
      {keys.length ? (
        <ul>
          <Place.Provider value={{ rows: "list" }}>
            {keys.map((k) => (
              <Node key={k} k={k} />
            ))}
          </Place.Provider>
        </ul>
      ) : (
        <p className="dash-lane__empty">{text(node.empty)}</p>
      )}
    </section>
  );
}
