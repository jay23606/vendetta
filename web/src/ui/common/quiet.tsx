// Quiet design primitives and state glyphs (REDESIGN-SPEC.md, Quiet.swift).
import { Users } from "lucide-react";
import { type ReactNode } from "react";
import { type AgentState, stateLabel } from "../../kit/models";
import { cx } from "./controls";

export const stateTone: Record<AgentState, string> = {
  running: "live",
  idle: "ready",
  question: "ask",
  approval: "alarm",
  starting: "quiet",
  team_working: "live",
  limited: "limit",
  unknown: "quiet",
  exited: "quiet",
};

/** A glyph in the state's tone: its shape says the state too. A starting agent's spins; a manager whose team works shows the team glyph. */
export function StateDot({ state, size = 10 }: { state: AgentState; size?: number }) {
  return (
    <span
      className={cx("state-dot", `tone-${stateTone[state]}`, state === "starting" && "is-starting", state === "team_working" && "is-team")}
      style={{ width: size, height: size }}
      role="img"
      aria-label={stateLabel[state]}
      title={stateLabel[state]}
    >
      {state === "team_working" && <TeamGlyph size={size} />}
    </span>
  );
}

/** The team glyph a manager whose team works shows for its state. */
function TeamGlyph({ size }: { size: number }) {
  return <Users className="state-dot__team" size={Math.max(size, 9)} fill="currentColor" strokeWidth={1.5} aria-hidden />;
}

/** The state as its shape in its tone. `mono` greys it, but for the states that need the owner. */
export function StateGlyph({ state, size = 10, mono = false }: { state: AgentState; size?: number; mono?: boolean }) {
  return (
    <span
      className={cx("state-dot", `tone-${stateTone[state]}`, state === "starting" && "is-starting", state === "team_working" && "is-team", mono && "is-mono")}
      style={{ width: size, height: size, "--glyph": `${size}px` } as React.CSSProperties}
      role="img"
      aria-label={stateLabel[state]}
      title={stateLabel[state]}
    >
      {state === "team_working" && <TeamGlyph size={size} />}
    </span>
  );
}

export interface StateCount {
  state: AgentState;
  count: number;
}

/** Mono numbers beside their glyphs, both in the state's tone; exited stays grey. */
export function GlyphCounts({ counts, label }: { counts: StateCount[]; /** As the kit reads them aloud. */ label: string }) {
  const shown = counts.filter((c) => c.count > 0);
  if (!shown.length) return null;
  return (
    <span className="q-counts" role="img" aria-label={label}>
      {shown.map((c) => (
        <span key={c.state} className={cx("q-counts__item", `tone-${stateTone[c.state]}`)} aria-hidden>
          {c.count}
          <StateGlyph state={c.state} size={9} />
        </span>
      ))}
    </span>
  );
}

/** A quiet section heading: room above, a small semibold label, a menu at the end, and a hairline beneath. */
export function SectionLabel({ title, children, className, as: Tag = "h2" }: { title: ReactNode; children?: ReactNode; className?: string; as?: "h2" | "h3" | "div" }) {
  return (
    <div className={cx("q-section", className)}>
      <Tag className="q-section__title">{title}</Tag>
      {children && <span className="q-section__end">{children}</span>}
    </div>
  );
}

/** A small property chip, like Linear's: provider, model, mode. Outlined; filled only when active (muted, kept). */
export function Chip({ children, icon, active = false, title, className }: { children: ReactNode; icon?: ReactNode; active?: boolean; title?: string; className?: string }) {
  return (
    <span className={cx("q-label", active && "is-active", className)} title={title}>
      {icon}
      {children}
    </span>
  );
}

/** Key and value rows: the label in muted sans at the left, the value at the right, a hairline beneath; no boxes. */
export function RuledTable({ children, className, label }: { children: ReactNode; className?: string; label?: string }) {
  return (
    <dl className={cx("q-ruled", className)} aria-label={label}>
      {children}
    </dl>
  );
}

/** `mono` sets a figure, code, or path in mono. */
export function RuledRow({ label, children, mono = false, className }: { label: ReactNode; children: ReactNode; mono?: boolean; className?: string }) {
  return (
    <div className={cx("q-ruled__row", className)}>
      <dt className="q-ruled__label">{label}</dt>
      <dd className={cx("q-ruled__value", mono && "is-mono")}>{children}</dd>
    </div>
  );
}

/** A state's glyph and words in its tone, with no fill behind them: `◆ Asks: …`. */
export function TintedStatus({ state, children, glyph = true, className }: { state: AgentState; children: ReactNode; glyph?: boolean; className?: string }) {
  return (
    <span className={cx("q-status", `tone-${stateTone[state]}`, className)}>
      {glyph && <StateGlyph state={state} size={9} />}
      <span className="q-status__text">{children}</span>
    </span>
  );
}

/** Unread: a small dot before the title, in ink, grey for a muted chat. */
export function UnreadDot({ muted = false }: { muted?: boolean }) {
  return <span className={cx("q-unread-dot", muted && "is-muted")} aria-hidden />;
}

/** A figure set large and light in tabular numerals, with a small label; muted once finished. */
export function BigNumerals({ value, label, finished = false }: { value: ReactNode; label?: ReactNode; finished?: boolean }) {
  return (
    <span className={cx("q-numerals", finished && "is-finished")}>
      <span className="q-numerals__value">{value}</span>
      {label && <span className="q-numerals__label">{label}</span>}
    </span>
  );
}

export type StepStatus = "done" | "current" | "pending" | "blocked" | "abandoned";
export interface QuietStep {
  text: ReactNode;
  status: StepStatus;
}

const STEP_MARK: Record<StepStatus, string> = { done: "✓", current: "", pending: "", blocked: "!", abandoned: "–" };
const STEP_SPOKEN: Record<StepStatus, string> = { done: "Done", current: "In progress", pending: "Pending", blocked: "Blocked", abandoned: "Abandoned" };

/** Steps joined by a hairline: a check disc when done, a turning arc when current, hollow while pending. */
export function StepTimeline({ steps, className }: { steps: QuietStep[]; className?: string }) {
  return (
    <ol className={cx("q-steps", className)}>
      {steps.map((step, i) => (
        <li key={i} className={cx("q-step", `is-${step.status}`)}>
          <span className="q-step__marker" aria-hidden>
            {STEP_MARK[step.status]}
          </span>
          <span>
            <span className="visually-hidden">{STEP_SPOKEN[step.status]}: </span>
            {step.text}
          </span>
        </li>
      ))}
    </ol>
  );
}
