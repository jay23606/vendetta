// The Master's personal tasks: a list, a week calendar, and the editor. Every
// change goes through the hub's own mutation, so Telegram shows the same thing.
import { Check, ChevronLeft, ChevronRight, Circle, Flag, List, ListChecks, Moon, MoreHorizontal, Plus, RotateCw } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import {
  type AgendaEntry,
  type HubTime,
  type PersonalTask,
  MAX_NOTES,
  PRIORITIES,
  SNOOZES,
  type TaskChange,
  type TaskList,
  type TaskPriority,
  type TaskSection,
  type TaskStatus,
  agenda,
  changeDetails,
  changePriority,
  changeSnooze,
  changeStatus,
  hubStart,
  load,
  ordered,
  overdue,
  priorityRank,
  sameHubTime,
  snoozeDate,
  snoozed,
  statusLabel,
  taskSections,
  nextBoundary,
} from "../kit/tasks";
import { addDays, dayString, formatDay, formatMoment, formatTime, localZone, sameDay, startOfDay, startOfWeek, validZone, zonedInstant, zonedParts } from "../kit/time";
import * as chat from "../kit/chatState";
import { routePath, store, useApp } from "../model/store";
import { Button, Dialog, Empty, Menu, type MenuItem, SectionLabel, Segmented, SkeletonRows, Spinner, Switch, cx, separator, useMenu } from "./common";
import { ProjectSquare } from "./plugin/AgentCard";
import { useDaySwipe, usePullToRefresh, useSwipeActions } from "./touch";
import { usePhone } from "./viewport";

/** A day in the middle of a sentence: "today", "Fri 30 Oct". */
const within = (words: string) => words.replace(/^(Today|Tomorrow|Yesterday)/, (day) => day.toLowerCase());

function describe(time: HubTime): string {
  return within(time.kind === "day" ? formatDay(hubStart(time) ?? new Date(), time.zone) : formatMoment(time.at, time.zone));
}

const capital = (p: TaskPriority) => p[0].toUpperCase() + p.slice(1);

/** What is late, what is for today, then the rest: by project with personal ones after them, or in one project by when. */
function listSections(tasks: readonly PersonalTask[], byProject: boolean, zone: string, now: Date): TaskSection[] {
  const tomorrow = addDays(startOfDay(now, zone), 1, zone);
  const isLate = (t: PersonalTask) => !snoozed(t, now) && overdue(t, now);
  const isToday = (t: PersonalTask) => !snoozed(t, now) && !overdue(t, now) && [t.deadline, t.scheduled].some((time) => time && (hubStart(time) ?? tomorrow) < tomorrow);
  const inOrder = ordered({ available: true, tasks: [...tasks], timezone: zone, pending: 0 }, now);
  const rest = taskSections(tasks.filter((t) => !isLate(t) && !isToday(t)), byProject, now);
  return [
    { title: "Overdue", personal: false, tasks: inOrder.filter(isLate) },
    { title: "Today", personal: false, tasks: inOrder.filter(isToday) },
    ...rest.filter((s) => s.project !== undefined),
    ...rest.filter((s) => s.personal),
    ...rest.filter((s) => s.project === undefined && !s.personal),
  ].filter((s) => s.tasks.length > 0);
}

/** `showProject` narrows the list to the task's project, where it is not narrowed already. */
function taskMenu(task: PersonalTask, zone: string, apply: (c: TaskChange) => void, edit: () => void, showProject?: () => void): MenuItem[] {
  return [
    { label: "Done", icon: <Check size={15} />, onSelect: () => apply(changeStatus(task, "done")) },
    { label: "Edit", icon: <List size={15} />, onSelect: edit },
    {
      label: "Snooze",
      icon: <Moon size={15} />,
      items: [
        ...SNOOZES.map((s) => ({ label: s.title, onSelect: () => apply(changeSnooze(task, snoozeDate(s.id, zone))) })),
        ...(task.snoozedUntil ? [{ label: "Stop snoozing", onSelect: () => apply(changeSnooze(task)) }] : []),
      ],
    },
    { label: "Priority", icon: <Flag size={15} />, items: [...PRIORITIES].reverse().map((p) => ({ label: capital(p), checked: p === task.priority, onSelect: () => apply(changePriority(task, p)) })) },
    { label: "Status", icon: <Circle size={15} />, items: (["open", "in_progress", "blocked"] as TaskStatus[]).map((s) => ({ label: statusLabel[s], checked: s === task.status, onSelect: () => apply(changeStatus(task, s)) })) },
    ...(showProject ? [{ label: `All tasks in ${task.projectIds[0]}`, icon: <ListChecks size={15} />, onSelect: showProject }] : []),
    separator,
    { label: "Cancel task", danger: true, onSelect: () => apply(changeStatus(task, "canceled")) },
  ];
}

/** What a task's row says under its title, most pressing first. */
function taskFacts(task: PersonalTask, zone: string, now: Date, project: boolean): { key: string; text: ReactNode; tone?: "late" | "high" | "active" }[] {
  const start = task.scheduled && hubStart(task.scheduled);
  // The first line of the notes, without a list's dash.
  const notes = task.details.trim().split("\n")[0].replace(/^[-*]\s+/, "");
  return [
    ...(snoozed(task, now) ? [{ key: "snoozed", text: `Snoozed until ${within(formatMoment(task.snoozedUntil!, task.deadline?.zone ?? task.scheduled?.zone ?? zone))}` }] : []),
    ...(task.deadline ? [{ key: "due", text: `Due ${describe(task.deadline)}`, tone: overdue(task, now) ? ("late" as const) : undefined }] : []),
    ...(task.scheduled ? [{ key: "start", text: `${start && start < startOfDay(now, zone) ? "Planned" : "Starts"} ${describe(task.scheduled)}` }] : []),
    ...(priorityRank(task.priority) >= 2 ? [{ key: "priority", text: capital(task.priority), tone: "high" as const }] : []),
    ...(task.status === "in_progress" ? [{ key: "status", text: "In progress", tone: "active" as const }] : task.status === "blocked" ? [{ key: "status", text: statusLabel.blocked, tone: "high" as const }] : []),
    ...(project && task.projectIds[0] ? [{ key: "project", text: task.projectIds[0] }] : []),
    ...(notes ? [{ key: "notes", text: <span className="task__notes">{notes}</span> }] : []),
  ];
}

function TaskRow({ task, zone, busy, project, complete, edit, apply, showProject }: { task: PersonalTask; zone: string; busy: boolean; /** Its section does not say which project it is in. */ project: boolean; complete: () => void; edit: () => void; apply: (c: TaskChange) => void; showProject?: () => void }) {
  const menu = useMenu();
  const now = new Date();
  // A finger's swipe, as the iOS task list: right marks it done, left snoozes it to tomorrow morning.
  const swipe = useSwipeActions(
    busy
      ? {}
      : {
          leading: [{ label: "Done", icon: <Check size={18} />, tone: "live", onSelect: complete }],
          trailing: [{ label: "Tomorrow", icon: <Moon size={18} />, onSelect: () => apply(changeSnooze(task, snoozeDate("tomorrow", zone))) }],
        },
  );
  const facts = taskFacts(task, zone, now, project);
  return (
    <li className={cx("item", "task", snoozed(task, now) && "is-snoozed", swipe.className)} ref={swipe.ref} style={swipe.style} onPointerDown={swipe.onPointerDown} onContextMenu={menu.fromContext}>
      {swipe.layer}
      <button type="button" className="task__check" onClick={complete} disabled={busy} aria-label={`Mark ${task.title} done`} title="Mark as done">
        {busy ? <Spinner size={14} /> : <span className="task__box"><Check size={12} strokeWidth={2.5} aria-hidden /></span>}
      </button>
      <button type="button" className="item__body task__body" onClick={edit}>
        <span className="item__title">{task.title}</span>
        {facts.length > 0 && (
          <span className="item__sub">
            {facts.map((fact, i) => (
              <span key={fact.key}>
                {i > 0 && " · "}
                <span className={cx(fact.tone && `is-${fact.tone}`)}>{fact.text}</span>
              </span>
            ))}
          </span>
        )}
      </button>
      <span className="item__control">
        <Button variant="ghost" size="sm" label={`Actions for ${task.title}`} icon={<MoreHorizontal size={16} />} onClick={menu.fromButton} className="task__more" />
      </span>
      {menu.at && <Menu at={menu.at} onClose={menu.close} items={taskMenu(task, zone, apply, edit, showProject)} />}
    </li>
  );
}

/** An optional day, with or without a time, edited in the hub's zone. */
interface DateChoice {
  on: boolean;
  timed: boolean;
  day: string;
  time: string;
}

function choice(time: HubTime | undefined, defaultHour: number, zone: string): DateChoice {
  if (!time) return { on: false, timed: false, day: dayString(new Date(), zone), time: `${String(defaultHour).padStart(2, "0")}:00` };
  if (time.kind === "day") return { on: true, timed: false, day: time.date, time: `${String(defaultHour).padStart(2, "0")}:00` };
  const p = zonedParts(time.at, time.zone);
  return { on: true, timed: true, day: dayString(time.at, time.zone), time: `${String(p.hour).padStart(2, "0")}:${String(p.minute).padStart(2, "0")}` };
}

function value(c: DateChoice, zone: string): HubTime | undefined {
  if (!c.on || !c.day) return undefined;
  if (!c.timed) return { kind: "day", date: c.day, zone };
  const [y, m, d] = c.day.split("-").map(Number);
  const [h, mi] = c.time.split(":").map(Number);
  return { kind: "moment", at: zonedInstant(y, m, d, h || 0, mi || 0, zone), zone };
}

/** A date as a switch row: on, its day and time open in place. */
function DateField({ label, c, set, footer }: { label: string; c: DateChoice; set: (c: DateChoice) => void; footer?: string }) {
  return (
    <div className="item date-field" role="group" aria-label={label}>
      <span className="item__body">
        <span className="item__title">{label}</span>
        {c.on && footer && !c.timed && <span className="item__sub">{footer}</span>}
        {c.on && (
          <span className="date-field__inputs">
            <input type="date" value={c.day} onChange={(e) => set({ ...c, day: e.target.value })} aria-label={`${label} day`} />
            <label className="inline-check">
              <input type="checkbox" checked={c.timed} onChange={(e) => set({ ...c, timed: e.target.checked })} /> At a time
            </label>
            {c.timed && <input type="time" value={c.time} onChange={(e) => set({ ...c, time: e.target.value })} aria-label={`${label} time`} />}
          </span>
        )}
      </span>
      <span className="item__control">
        <Switch checked={c.on} onChange={(on) => set({ ...c, on })} label={label} />
      </span>
    </div>
  );
}

/** Projects with agents or sessions, and any a task already names. */
function projectChoices(current: string): string[] {
  const names = [...chat.tree(store.state).sections.map((s) => s.title), ...(store.projects ?? []).map((p) => p.name), ...(store.tasks?.tasks ?? []).flatMap((t) => t.projectIds), current];
  return [...new Set(names.filter((n) => n && n !== "Master"))].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
}

/** Creates a task, filed under `project` when given, or edits one. */
export function TaskEditor({ task, project: filed, zone, onClose }: { task?: PersonalTask; project?: string; zone: string; onClose: () => void }) {
  const [title, setTitle] = useState(task?.title ?? "");
  const [notes, setNotes] = useState(task?.details ?? "");
  const notesTooLong = new TextEncoder().encode(notes.trim()).length > MAX_NOTES;
  // The project it's filed under; empty is personal.
  const [project, setProject] = useState(task ? (task.projectIds[0] ?? "") : (filed ?? ""));
  useApp((s) => s.projects);
  useEffect(() => {
    if (!store.projects) store.refreshProjects();
  }, []);
  // Changing the project keeps any further ones the task names.
  const rest = task ? task.projectIds.slice(1).filter((p) => p !== project) : [];
  const projects = project ? [project, ...rest] : rest;
  const [priority, setPriority] = useState<TaskPriority>(task?.priority ?? "normal");
  const [status, setStatus] = useState<TaskStatus>(task?.status ?? "open");
  const [start, setStart] = useState(() => choice(task?.scheduled, 9, zone));
  const [deadline, setDeadline] = useState(() => choice(task?.deadline, 17, zone));
  const [saving, setSaving] = useState(false);
  const [waking, setWaking] = useState(false);
  const trimmed = title.trim();
  const changed = !task || trimmed !== task.title || notes.trim() !== task.details || priority !== task.priority || status !== task.status || projects.join("\n") !== task.projectIds.join("\n") || !sameHubTime(value(start, zone), task.scheduled) || !sameHubTime(value(deadline, zone), task.deadline);
  const canSave = !!trimmed && !saving && changed && !notesTooLong;
  const save = async () => {
    if (!canSave) return;
    setSaving(true);
    const applied = await store.changeTask(
      changeDetails(task, { title: trimmed, notes, scheduled: value(start, zone), deadline: value(deadline, zone), priority, status: task ? status : undefined, projects }),
      task ? undefined : "Task added",
    );
    setSaving(false);
    if (applied) onClose();
  };
  const resting = !!task && snoozed(task);
  return (
    <Dialog
      title={task ? "Edit task" : "New task"}
      onClose={onClose}
      dismissable={!saving}
      footer={
        <>
          <Button onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <Button variant="primary" onClick={save} disabled={!canSave} busy={saving}>
            {task ? "Save" : "Add"}
          </Button>
        </>
      }
    >
      <form
        className="form task-editor"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <label className="field">
          <span className="field__label">Title</span>
          <textarea
            className="task-editor__title"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
              e.preventDefault();
              void save();
            }}
            rows={1}
            autoFocus={!task}
            name="title"
          />
        </label>
        <label className="field">
          <span className="field__label">Notes</span>
          <textarea className="field__notes" value={notes} onChange={(e) => setNotes(e.target.value)} rows={4} name="notes" />
          {notesTooLong && <span className="field__help is-error">Notes can be at most 16 KB.</span>}
        </label>
        <div className="field-row">
          <label className="field">
            <span className="field__label">Priority</span>
            <select value={priority} onChange={(e) => setPriority(e.target.value as TaskPriority)}>
              {PRIORITIES.map((p) => (
                <option key={p} value={p}>
                  {capital(p)}
                </option>
              ))}
            </select>
          </label>
          <label className="field task-editor__project">
            <span className="field__label">Project</span>
            <select value={project} onChange={(e) => setProject(e.target.value)}>
              <option value="">Personal</option>
              {projectChoices(project).map((p) => (
                <option key={p} value={p}>
                  {p}
                </option>
              ))}
            </select>
          </label>
          {task && (
            <label className="field">
              <span className="field__label">Status</span>
              <select value={status} onChange={(e) => setStatus(e.target.value as TaskStatus)}>
                {(["open", "in_progress", "blocked"] as TaskStatus[]).map((s) => (
                  <option key={s} value={s}>
                    {statusLabel[s]}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
        <div className="rows">
          <DateField label="Start" c={start} set={setStart} />
          <DateField label="Deadline" c={deadline} set={setDeadline} footer="Due by the end of the day" />
          {resting && (
            <div className="item">
              <span className="item__body">
                <span className="item__title">Snoozed until {within(formatMoment(task.snoozedUntil!, zone))}</span>
                <span className="item__sub is-prose">Only its reminders wait. The deadline stays.</span>
              </span>
              <span className="item__control">
                <Button
                  size="sm"
                  busy={waking}
                  disabled={saving}
                  onClick={async () => {
                    setWaking(true);
                    await store.changeTask(changeSnooze(task));
                    setWaking(false);
                    onClose();
                  }}
                >
                  Stop snoozing
                </Button>
              </span>
            </div>
          )}
        </div>
        {(start.on || deadline.on) && <p className="field__help">Times are in {zone}.</p>}
      </form>
    </Dialog>
  );
}

/** A task on the calendar: its title, then when, or what the day means for it. */
function EntryChip({ entry, zone, late, onOpen, style }: { entry: AgendaEntry; zone: string; late?: boolean; onOpen: () => void; style?: React.CSSProperties }) {
  const what = late && entry.task.deadline ? `Due ${describe(entry.task.deadline)}` : entry.carriedFrom ? `Planned ${describe(entry.carriedFrom)}` : entry.kind === "deadline" ? "Due" : "Starts";
  return (
    <button type="button" className={cx("calendar__entry", entry.time && "is-timed", late && "is-late")} onClick={onOpen} style={style} title={entry.task.title}>
      <span className="calendar__title">{entry.task.title}</span>
      <span className="calendar__meta">
        {what}
        {entry.time && <span className="num"> {formatTime(entry.time, zone)}</span>}
      </span>
    </button>
  );
}

const HOUR = 52;

/** Side-by-side columns for entries less than an hour apart. */
function columns(entries: AgendaEntry[]): Map<string, [number, number]> {
  const groups: AgendaEntry[][] = [];
  for (const entry of entries) {
    const last = groups[groups.length - 1]?.at(-1);
    if (last?.time && entry.time && entry.time.getTime() - last.time.getTime() < 3_600_000) groups[groups.length - 1].push(entry);
    else groups.push([entry]);
  }
  const result = new Map<string, [number, number]>();
  for (const group of groups) group.forEach((e, i) => result.set(e.id, [i, group.length]));
  return result;
}

function offset(time: Date, zone: string): number {
  const p = zonedParts(time, zone);
  return (p.hour + p.minute / 60) * HOUR;
}

/** To-dos across the week and through each day's hours, in the hub's zone. */
function TaskCalendar({ tasks, edit }: { tasks: TaskList; edit: (t: PersonalTask) => void }) {
  const zone = validZone(tasks.timezone) ? tasks.timezone : localZone();
  const [day, setDay] = useState(() => new Date());
  const [wide, setWide] = useState(true);
  const host = useRef<HTMLDivElement>(null);
  const timeline = useRef<HTMLDivElement>(null);
  const now = new Date();
  const week = startOfWeek(day, zone);
  const days = wide ? Array.from({ length: 7 }, (_, i) => addDays(week, i, zone)) : [startOfDay(day, zone)];
  const weekLoad = load(tasks, week, 7, now);
  const today = startOfDay(now, zone);
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setWide(el.clientWidth >= 820));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    const timed = days.flatMap((d) => agenda(tasks, d, now).filter((e) => e.time));
    const first = timed.map((e) => zonedParts(e.time!, zone).hour).sort((a, b) => a - b)[0];
    const hour = first ?? (days.some((d) => sameDay(d, now, zone)) ? zonedParts(now, zone).hour : 8);
    timeline.current?.scrollTo({ top: Math.max(0, hour - 1) * HOUR });
    // Only when the shown days change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dayString(days[0], zone), wide]);
  const lateList = ordered(tasks, now).filter((t) => overdue(t, now));
  const showsToday = days.some((d) => sameDay(d, today, zone));
  const step = (n: number) => setDay((d) => addDays(d, n, zone));
  // A finger's swipe left shows the next day, right the one before, as on iOS; the week on a wide screen.
  useDaySwipe(host, (by) => step(wide ? 7 * by : by));
  return (
    <div
      className="calendar"
      ref={host}
      onKeyDown={(e) => {
        if ((e.target as HTMLElement).closest("input, textarea, select")) return;
        if (e.key === "ArrowLeft") step(wide ? -7 : -1);
        if (e.key === "ArrowRight") step(wide ? 7 : 1);
      }}
    >
      <div className="calendar__bar">
        <h2 className="calendar__month">{new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric", timeZone: zone }).format(day)}</h2>
        <Button variant="ghost" size="sm" label={wide ? "Previous week" : "Previous day"} icon={<ChevronLeft size={16} />} onClick={() => step(wide ? -7 : -1)} />
        <Button variant="ghost" size="sm" label={wide ? "Next week" : "Next day"} icon={<ChevronRight size={16} />} onClick={() => step(wide ? 7 : 1)} />
        <Button size="sm" disabled={showsToday} onClick={() => setDay(new Date())}>
          Today
        </Button>
        {lateList.length > 0 && <span className="late-label">{lateList.length} overdue</span>}
        <span className="screen__spacer" />
        <span className="calendar__zone">{zone}</span>
      </div>
      {!wide && (
        <div className="week-strip" role="tablist" aria-label="Week">
          {Array.from({ length: 7 }, (_, i) => addDays(week, i, zone)).map((d, i) => (
            <button
              type="button"
              key={i}
              role="tab"
              aria-selected={sameDay(d, day, zone)}
              className={cx("week-strip__day", sameDay(d, day, zone) && "is-on", sameDay(d, now, zone) && "is-today")}
              onClick={() => setDay(d)}
              aria-label={`${formatDay(d, zone)}, ${weekLoad[i]} items`}
            >
              <span className="week-strip__name">{new Intl.DateTimeFormat(undefined, { weekday: "narrow", timeZone: zone }).format(d)}</span>
              <span className="week-strip__num num">{zonedParts(d, zone).day}</span>
              <span className="week-strip__load" aria-hidden>
                {Array.from({ length: Math.min(weekLoad[i], 3) }, (_, j) => (
                  <span key={j} />
                ))}
              </span>
            </button>
          ))}
        </div>
      )}
      <div className="calendar__grid" style={{ "--days": days.length } as React.CSSProperties}>
        {wide && (
          <div className="calendar__heads">
            <span className="calendar__corner" />
            {days.map((d, i) => (
              <button type="button" key={i} className={cx("calendar__head", sameDay(d, now, zone) && "is-today")} onClick={() => setDay(d)}>
                {new Intl.DateTimeFormat(undefined, { weekday: "short", timeZone: zone }).format(d)}
                <span className="num calendar__date">{zonedParts(d, zone).day}</span>
              </button>
            ))}
          </div>
        )}
        <div className="calendar__allday">
          <span className="calendar__corner">All day</span>
          {days.map((d, i) => {
            const entries = agenda(tasks, d, now).filter((e) => !e.time);
            const late = sameDay(d, now, zone) ? lateList : [];
            return (
              <div key={i} className={cx("calendar__cell", wide && sameDay(d, now, zone) && "is-today")}>
                {late.map((t) => (
                  <EntryChip key={`late-${t.id}`} entry={{ id: `late-${t.id}`, task: t, kind: "deadline" }} zone={zone} late onOpen={() => edit(t)} />
                ))}
                {entries.map((e) => (
                  <EntryChip key={e.id} entry={e} zone={zone} onOpen={() => edit(e.task)} />
                ))}
              </div>
            );
          })}
        </div>
        <div className="calendar__timeline" ref={timeline}>
          <div className="calendar__hours" style={{ height: HOUR * 24 }}>
            {Array.from({ length: 24 }, (_, h) => (
              <div key={h} className="calendar__hour" style={{ top: h * HOUR }}>
                <span className="num">{String(h).padStart(2, "0")}:00</span>
              </div>
            ))}
            <div className="calendar__days">
              {days.map((d, i) => {
                const timed = agenda(tasks, d, now).filter((e) => e.time);
                const cols = columns(timed);
                return (
                  <div key={i} className={cx("calendar__day", wide && sameDay(d, now, zone) && "is-today")}>
                    <div className="calendar__items">
                    {sameDay(d, now, zone) && <span className="now-line" style={{ top: offset(now, zone) }} aria-hidden />}
                    {timed.map((e) => {
                      const [col, count] = cols.get(e.id) ?? [0, 1];
                      return (
                        <EntryChip
                          key={e.id}
                          entry={e}
                          zone={zone}
                          onOpen={() => edit(e.task)}
                          style={{ top: offset(e.time!, zone), height: HOUR - 6, left: `calc(${(100 / count) * col}% + 2px)`, width: `calc(${100 / count}% - 4px)` }}
                        />
                      );
                    })}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

/** The hub's tasks by project, or with `project` only the tasks filed under it. */
export function Tasks({ project, open }: { project?: string; open?: string }) {
  const all = useApp((s) => s.tasks);
  const tasks = useMemo(() => (all && project !== undefined ? { ...all, tasks: all.tasks.filter((t) => t.projectIds.includes(project)) } : all), [all, project]);
  const loading = useApp((s) => s.tasksLoading);
  const online = useApp((s) => s.link.kind === "online");
  const calendar = useApp((s) => s.tasksCalendar);
  const phone = usePhone();
  const [editing, setEditing] = useState<{ task?: PersonalTask } | null>(null);
  // A task named in the address opens once the list has it.
  const [opened, setOpened] = useState<string>();
  useEffect(() => {
    const task = open && open !== opened ? tasks?.tasks.find((t) => t.id === open) : undefined;
    if (task) {
      setOpened(open);
      setEditing({ task });
    }
  }, [open, opened, tasks]);
  const [working, setWorking] = useState<Set<string>>(new Set());
  const pull = usePullToRefresh(() => store.refreshTasks());
  // Completed here this session, kept visible so they can be reopened.
  const [finished, setFinished] = useState<PersonalTask[]>([]);
  useEffect(() => {
    // Reconnects already reread the list.
    if (online && !store.tasksLoading) store.refreshTasks();
  }, [online]);
  const zone = tasks?.timezone ?? localZone();
  const busy = (id: string, on: boolean) =>
    setWorking((w) => {
      const next = new Set(w);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  const apply = async (change: TaskChange) => {
    if (!change.id || working.has(change.id)) return;
    busy(change.id, true);
    await store.changeTask(change);
    busy(change.id, false);
  };
  const complete = async (task: PersonalTask) => {
    if (working.has(task.id)) return;
    busy(task.id, true);
    const result = await store.changeTask(changeStatus(task, "done"));
    if (result) setFinished((f) => [...f, { ...task, status: "done", hash: typeof result.hash === "string" ? result.hash : task.hash }]);
    busy(task.id, false);
  };
  const reopen = async (task: PersonalTask) => {
    busy(task.id, true);
    if (await store.changeTask(changeStatus(task, "open"))) setFinished((f) => f.filter((t) => t.id !== task.id));
    busy(task.id, false);
  };
  // Read again when a deadline passes or a snooze ends.
  const [tick, setTick] = useState(0);
  const { sections, boundary } = useMemo(() => {
    if (!tasks?.available) return { sections: [] as TaskSection[], boundary: undefined };
    const open = tasks.tasks.filter((t) => !finished.some((f) => f.id === t.id));
    const now = new Date();
    // The day itself changes what is for today.
    const next = [nextBoundary(open, now), addDays(startOfDay(now, zone), 1, zone)].filter((d) => !!d);
    return { sections: listSections(open, project === undefined, zone, now), boundary: new Date(Math.min(...next.map((d) => d.getTime()))) };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tasks, finished, project, zone, tick]);
  useEffect(() => {
    if (!boundary) return;
    const timer = setTimeout(() => setTick((t) => t + 1), Math.min(2 ** 31 - 1, Math.max(0, boundary.getTime() - Date.now()) + 500));
    return () => clearTimeout(timer);
  }, [boundary]);

  const count = tasks?.available ? tasks.tasks.filter((t) => !finished.some((f) => f.id === t.id)).length : 0;
  return (
    <main className="screen screen--tasks" aria-label="Tasks">
      <header className="screen__head">
        {project !== undefined && <ProjectSquare project={project} />}
        <h1>{project ?? "Tasks"}</h1>
        {count > 0 && <span className="screen__sub">{project !== undefined ? `${count} ${count === 1 ? "task" : "tasks"}` : `${count} open`}</span>}
        {project !== undefined && !phone && (
          <Button variant="ghost" size="sm" onClick={() => store.show({ kind: "tasks" })}>
            All tasks
          </Button>
        )}
        <span className="screen__spacer" />
        {tasks?.available && (
          <Segmented
            label="View"
            value={calendar ? "calendar" : "list"}
            onChange={(v) => store.setTasksCalendar(v === "calendar")}
            options={[
              { value: "list", label: "List" },
              { value: "calendar", label: "Calendar" },
            ]}
          />
        )}
        <Button variant="ghost" label="Refresh" icon={loading ? <Spinner /> : <RotateCw size={16} />} onClick={() => store.refreshTasks()} />
        {tasks?.available && (
          <Button variant="primary" className="screen__add" icon={<Plus size={16} />} onClick={() => setEditing({})}>
            New task
          </Button>
        )}
      </header>
      {!tasks ? (
        <div className="screen__body">
          <div className="screen__col">
            <SkeletonRows count={5} label="Loading tasks" />
          </div>
        </div>
      ) : !tasks.available ? (
        <div className="screen__body">
          <Empty title="Tasks unavailable" action={<Button onClick={() => store.refreshTasks()}>Try again</Button>}>
            {tasks.message ?? "Try again later."}
          </Empty>
        </div>
      ) : calendar ? (
        <div className="screen__body screen__body--flush">
          <TaskCalendar tasks={tasks} edit={(t) => setEditing({ task: t })} />
        </div>
      ) : (
        <div className="screen__body" ref={pull.ref}>
          {pull.indicator}
          <div className="screen__col tasks">
            {!sections.length && !finished.length && <Empty title="No tasks">{project !== undefined ? `Nothing to do in ${project}. New task adds one.` : "Nothing to do. New task adds one, or tell Master."}</Empty>}
            {sections.map((section) => (
              <section key={section.title} className="task-section">
                <SectionLabel
                  className={cx(section.project && "task-section__project", section.title === "Overdue" && "is-late")}
                  title={
                    <>
                      {section.project ? (
                        <a href={`#/${routePath({ kind: "tasks", project: section.project })}`} title="Show only this project's tasks">
                          <ProjectSquare project={section.project} />
                          {section.project}
                        </a>
                      ) : (
                        section.title
                      )}{" "}
                      <span className="num">{section.tasks.length}</span>
                    </>
                  }
                />
                <ul className="rows">
                  {section.tasks.map((task) => (
                    <TaskRow
                      key={task.id}
                      task={task}
                      zone={zone}
                      busy={working.has(task.id)}
                      project={project === undefined && !section.project}
                      complete={() => complete(task)}
                      edit={() => setEditing({ task })}
                      apply={apply}
                      showProject={project === undefined && task.projectIds[0] ? () => store.show({ kind: "tasks", project: task.projectIds[0] }) : undefined}
                    />
                  ))}
                </ul>
              </section>
            ))}
            {finished.length > 0 && (
              <section className="task-section">
                <SectionLabel
                  title={
                    <>
                      Done <span className="num">{finished.length}</span>
                    </>
                  }
                />
                <ul className="rows">
                  {finished.map((task) => (
                    <li key={task.id} className="item task is-done">
                      <span className="task__check" aria-hidden>
                        <span className="task__box is-on">
                          <Check size={12} strokeWidth={2.5} />
                        </span>
                      </span>
                      <span className="item__body">
                        <span className="item__title">{task.title}</span>
                      </span>
                      <span className="item__control">
                        <Button size="sm" onClick={() => reopen(task)} busy={working.has(task.id)}>
                          Reopen
                        </Button>
                      </span>
                    </li>
                  ))}
                </ul>
              </section>
            )}
            {project !== undefined && phone && (
              <Button className="tasks__all" onClick={() => store.show({ kind: "tasks" })}>
                All tasks
              </Button>
            )}
            {tasks.pending > 0 && <p className="tasks__pending">{tasks.pending === 1 ? "1 note is waiting for Master to make it a task." : `${tasks.pending} notes are waiting for Master to make them tasks.`}</p>}
          </div>
        </div>
      )}
      {editing && <TaskEditor task={editing.task} project={project} zone={zone} onClose={() => setEditing(null)} />}
    </main>
  );
}
