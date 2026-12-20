// Home, with no chat open: one notice line, what needs the owner answered where it stands, what is ready to review,
// then what runs next, what is due today, and the plan's usage.
import { useMemo } from "react";
import * as chat from "../kit/chatState";
import { rowRight } from "../kit/lists";
import { useMinute } from "./minute";
import { sectionOf, useSections } from "./sections";
import { when } from "../kit/overview";
import { type FileNeed, fileNeed, fileNeedSpoken, homeTree } from "../kit/projects";
import { type PersonalTask, agenda, overdue, snoozed } from "../kit/tasks";
import { shortLimit } from "../kit/usage";
import { ago } from "../kit/words";
import { priorityCards } from "../model/priority";
import { type PriorityCard } from "../model/priority";
import { routePath, store, useApp } from "../model/store";
import { Button, StateGlyph, cx, providerName } from "./common";
import { useMasterUsage } from "./plugin/UsagePart";
import { Meter } from "./Usage";

/** How many Review rows and column rows show before the rest are a click away. */
const REVIEW = 6;
const ROWS = 4;

function useProjectOf(topic: string): string | undefined {
  return useApp((s) => {
    const group = s.state.topics[topic]?.group;
    return group ? s.state.groups[group]?.name : undefined;
  });
}

/** One line for what the owner must look at before anything else: trust requests, schedules to recover. */
function Notice() {
  const files = useApp((s) => s.projectFiles);
  const view = useApp((s) => s.view);
  const schedules = useApp((s) => s.schedules?.schedules.filter((x) => x.recoveryNeeded).length ?? 0);
  const waiting = useMemo(() => {
    const projects = homeTree(view).sections.map((section) => section.title);
    return projects.flatMap((project) => {
      const need = files ? fileNeed(files, project) : undefined;
      return need ? [{ project, need }] : [];
    });
  }, [view, files]);
  if (!waiting.length && !schedules) return null;
  const first = waiting[0];
  const parts = [
    waiting.length === 1 ? `${first.project}: ${fileNeedSpoken(first.need as FileNeed)}` : waiting.length > 1 ? `${waiting.length} projects wait for you: ${waiting.map((w) => w.project).join(", ")}` : undefined,
    schedules ? `${schedules} ${schedules === 1 ? "schedule needs" : "schedules need"} recovery` : undefined,
  ].filter(Boolean);
  const href = first ? `#/${routePath({ kind: "project", project: first.project })}` : `#/${routePath({ kind: "schedules" })}`;
  return (
    <p className="home__notice" role="status">
      <span className="home__notice-text">{parts.join(" · ")}</span>
      <a className="home__link" href={href}>
        Review
      </a>
    </p>
  );
}

function NeedCard({ card }: { card: PriorityCard }) {
  const project = useProjectOf(card.topic);
  const approval = card.kind === "approval";
  const message = () => chat.find(store.state, card.topic, card.message);
  // An approval offers every button its dialog has; a question its options.
  const buttons = approval ? (message()?.buttons.flat() ?? [card.allow, card.deny].flatMap((c) => (c ? [c] : []))) : card.options;
  return (
    <article className="home-card" aria-label={`${card.title} ${approval ? "needs approval" : "asks"}`}>
      <header className="home-card__head">
        <StateGlyph state={approval ? "approval" : "question"} size={9} />
        <a className="home-card__title" href={`#/topic/${encodeURIComponent(card.topic)}`}>
          {card.title}
        </a>
        {project && (
          <span className="home-card__project">{project}</span>
        )}
        <span className="home-card__age num">{ago(card.ts)}</span>
      </header>
      {approval && card.code ? <code className="home-card__code">{card.code}</code> : <p className="home-card__text">{card.text}</p>}
      <div className="home-card__actions">
        {buttons.map((button) => (
          <Button
            key={button.data}
            size="sm"
            variant={approval && button.data === card.allow?.data ? "primary" : "secondary"}
            onClick={() => {
              const m = message();
              if (m) store.press(button, m);
            }}
          >
            {button.text}
          </Button>
        ))}
      </div>
    </article>
  );
}

function ReviewRow({ topic }: { topic: string }) {
  const title = useApp((s) => chat.displayName(s.state, topic));
  const line = useApp((s) => chat.rowPreview(s.state, topic, s.state.topics[topic]?.state ?? "idle"));
  const unread = useApp((s) => chat.unread(s.state, topic) > 0);
  const at = useApp((s) => chat.activity(s.state, s.state.topics[topic]));
  const git = useApp((s) => s.state.topics[topic]?.git);
  const minute = useMinute();
  const right = useMemo(() => rowRight(at || undefined, Date.now(), git), [at, git, minute]);
  const project = useProjectOf(topic);
  return (
    <a className={cx("home-row", unread && "is-unread")} href={`#/topic/${encodeURIComponent(topic)}`}>
      <StateGlyph state="idle" size={9} />
      <span className="home-row__body">
        <span className="home-row__title">
          {title}
        </span>
        {(line || project) && <span className="home-row__line">{[project, line].filter(Boolean).join(" · ")}</span>}
      </span>
      <span className="home-row__age num">{right.waited ?? ago(at)}</span>
      {right.git && <span className={cx("row__git num", right.pull && right.pull !== "open" && "is-quiet")}>{right.git}</span>}
    </a>
  );
}

function Next() {
  const schedules = useApp((s) => s.schedules?.schedules);
  const next = useMemo(() => (schedules ?? []).filter((x) => x.enabled && x.nextRun && !x.consumed).sort((a, b) => a.nextRun!.getTime() - b.nextRun!.getTime()).slice(0, ROWS), [schedules]);
  return (
    <section className="home-col" aria-label="Next">
      <h2 className="home-col__head">Next</h2>
      {next.length === 0 && <p className="home-col__none">Nothing scheduled.</p>}
      {next.map((x) => (
        <a key={x.id} className="home-col__row" href={`#/${routePath({ kind: "schedule", id: x.id })}`}>
          <span className="home-col__when num">{when(x.nextRun!.getTime(), Date.now(), x.timezone)}</span>
          <span className="home-col__what">{x.id}</span>
          <span className="home-col__where">{x.tmuxSession}</span>
        </a>
      ))}
    </section>
  );
}

function Today() {
  const list = useApp((s) => s.tasks);
  const rows = useMemo(() => {
    if (!list?.available) return [];
    const now = new Date();
    const live = (t: PersonalTask) => t.status !== "done" && t.status !== "canceled" && !snoozed(t, now);
    const late = list.tasks.filter((t) => live(t) && overdue(t, now)).map((task) => ({ id: `${task.id}-late`, task, late: true, time: undefined as Date | undefined }));
    const today = agenda(list, now, now)
      .filter((e) => live(e.task) && !overdue(e.task, now))
      .map((e) => ({ id: e.id, task: e.task, late: false, time: e.time }));
    return [...late, ...today].slice(0, ROWS);
  }, [list]);
  if (!list?.available) return <section className="home-col" aria-label="Today"><h2 className="home-col__head">Today</h2><p className="home-col__none">No tasks here.</p></section>;
  return (
    <section className="home-col" aria-label="Today">
      <h2 className="home-col__head">Today</h2>
      {rows.length === 0 && <p className="home-col__none">Nothing due.</p>}
      {rows.map((row) => (
        <a key={row.id} className="home-col__row" href={`#/${routePath({ kind: "tasks", task: row.task.id })}`}>
          <span className={cx("home-col__when num", row.late && "is-late")}>{row.late ? "Overdue" : row.time ? row.time.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false }) : "Today"}</span>
          <span className="home-col__what">{row.task.title}</span>
        </a>
      ))}
    </section>
  );
}

function Usage() {
  const { info } = useMasterUsage();
  return (
    <section className="home-col" aria-label="Usage">
      <h2 className="home-col__head">Usage</h2>
      {!info && <p className="home-col__none">Not read yet.</p>}
      {info && info.limits.length === 0 && <p className="home-col__none">{info.supported ? "No limits recorded." : "Usage is not readable."}</p>}
      {info?.limits.slice(0, ROWS).map((limit, index) => {
        const percent = Math.round(limit.usedPercent);
        return (
          <div key={`${limit.name}-${index}`} className="home-col__row">
            <span className="home-col__what">
              {providerName(info.provider)} {shortLimit(limit)}
            </span>
            <Meter percent={percent} label={limit.name} text={`${percent}% used`} />
            <span className="home-col__when num">{percent}%</span>
          </div>
        );
      })}
    </section>
  );
}

export function Home() {
  const state = useApp((s) => s.state);
  const sections = useSections();
  // What waits on the owner now: a snoozed or settled chat's ask stays out.
  const needs = useMemo(() => {
    const asking = new Set((sectionOf(sections, "needs_you")?.rows ?? []).map((r) => r.topic));
    return [...priorityCards(state)].filter((card) => asking.has(card.topic)).sort((a, b) => a.ts - b.ts);
  }, [state, sections]);
  const review = useMemo(
    () =>
      (sectionOf(sections, "review")?.rows ?? [])
        .map((r) => r.topic)
        .filter((id) => !state.topics[id]?.master && chat.unread(state, id) > 0),
    [sections, state],
  );
  const caughtUp = needs.length === 0 && review.length === 0;
  return (
    <main className="screen home" aria-label="Home">
      <div className="home__col">
        <Notice />
        {caughtUp && <h1 className="home__caught">All caught up</h1>}
        {needs.length > 0 && (
          <section className="home__section" aria-label="Needs you">
            <h2 className="home__head">
              Needs you <span className="home__count num">{needs.length}</span>
              <span className="home__sub">oldest first</span>
            </h2>
            {needs.map((card) => (
              <NeedCard key={card.message} card={card} />
            ))}
          </section>
        )}
        {review.length > 0 && (
          <section className="home__section" aria-label="Review">
            <h2 className="home__head">
              Review <span className="home__count num">{review.length}</span>
            </h2>
            {review.slice(0, REVIEW).map((topic) => (
              <ReviewRow key={topic} topic={topic} />
            ))}
            {review.length > REVIEW && <p className="home__more">{review.length - REVIEW} more in the list</p>}
          </section>
        )}
        <div className="home__cols">
          <Next />
          <Today />
          <Usage />
        </div>
      </div>
    </main>
  );
}
