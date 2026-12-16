// The overview's agents and times as plugin pages show them: an agent card's
// agent, and when a run or a task comes up, as the shared kit words them.
// Named zones stay here: the kit takes their offsets.
import * as kit from "./rust";
import type * as Wire from "./wire";

export type OverviewAgent = Wire.OverviewAgent;

const zones = new Map<string, Intl.DateTimeFormat>();

/** The zone's offset east of UTC at `ms`, in milliseconds; the device's own without one. */
export function zoneOffset(ms: number, zone?: string): number {
  if (!zone) return -new Date(ms).getTimezoneOffset() * 60_000;
  let format = zones.get(zone);
  if (!format) {
    format = new Intl.DateTimeFormat("en-US", { timeZone: zone, hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric" });
    zones.set(zone, format);
  }
  const part = Object.fromEntries(format.formatToParts(new Date(ms)).map((p) => [p.type, Number(p.value)]));
  return Date.UTC(part.year, part.month - 1, part.day, part.hour, part.minute, part.second) - Math.floor(ms / 1000) * 1000;
}

/** A coming time: the hour today, else its day too, and how soon. */
export function when(ms: number, now = Date.now(), zone?: string): string {
  return kit.overviewWhen(ms, now, zoneOffset(ms, zone), zoneOffset(now, zone));
}

/** When a task of today is due: overdue, since its passed start, a time, or the whole day. */
export function taskDue(task: Wire.OverviewTask, zone?: string, now = Date.now()): string {
  const at = task.due_ms ?? now;
  return kit.overviewTaskDue(task.overdue, task.deadline, task.all_day, task.due_ms, now, zoneOffset(at, zone), zoneOffset(now, zone));
}
