// Design primitives and state glyphs, as iOS's Quiet.swift has them.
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

/** Each state's sign on its disc, on a 16-unit square: ? asks, ! needs approval, a clock waits for its limit, a check is ready. */
const SIGN: Partial<Record<AgentState, ReactNode>> = {
  question: (
    <>
      <path className="state-dot__sign" d="M6.1 6.2a1.95 1.95 0 1 1 2.9 1.7c-.6.35-1 .7-1 1.35" />
      <circle className="state-dot__stop" cx={8} cy={11.6} r={0.95} />
    </>
  ),
  approval: (
    <>
      <path className="state-dot__sign" d="M8 4.2v4.4" />
      <circle className="state-dot__stop" cx={8} cy={11.4} r={1} />
    </>
  ),
  limited: <path className="state-dot__sign" d="M8 4.6V8l2.2 1.5" />,
  idle: <path className="state-dot__sign" d="m4.9 8.2 2.1 2.1 4.1-4.4" />,
};

/** An agent's state: one circle, its tone and its sign. At work an arc turns, about a dot when it is the manager's team
 * that works; a starting agent's turns in grey, and one that is gone leaves the circle. `mono` greys every state but the
 * ones that need the owner. */
export function StateGlyph({ state, size = 14, mono = false }: { state: AgentState; size?: number; mono?: boolean }) {
  const turning = state === "running" || state === "team_working" || state === "starting";
  return (
    <span
      className={cx("state-dot", `tone-${stateTone[state]}`, turning && "is-turning", state === "starting" && "is-starting", state === "team_working" && "is-team", mono && "is-mono")}
      style={{ width: size, height: size }}
      role="img"
      aria-label={stateLabel[state]}
      title={stateLabel[state]}
    >
      <svg viewBox="0 0 16 16" aria-hidden>
        {SIGN[state] ? (
          <>
            <circle className="state-dot__disc" cx={8} cy={8} r={8} />
            {SIGN[state]}
          </>
        ) : (
          <>
            {state !== "starting" && <circle className="state-dot__track" cx={8} cy={8} r={6.6} />}
            {turning && <path className="state-dot__arc" d="M8 1.4a6.6 6.6 0 0 1 6.6 6.6" />}
            {state === "team_working" && <circle className="state-dot__core" cx={8} cy={8} r={2.6} />}
          </>
        )}
      </svg>
    </span>
  );
}

export interface StateCount {
  state: AgentState;
  count: number;
}

/** How many are in each state: the number beside its glyph, both in the state's tone. */
export function GlyphCounts({ counts, label }: { counts: StateCount[]; /** As the kit reads them aloud. */ label: string }) {
  const shown = counts.filter((c) => c.count > 0);
  if (!shown.length) return null;
  return (
    <span className="q-counts" role="img" aria-label={label}>
      {shown.map((c) => (
        <span key={c.state} className={cx("q-counts__item", `tone-${stateTone[c.state]}`)} aria-hidden>
          {c.count}
          <StateGlyph state={c.state} size={12} />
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

/** A small property: provider, model, mode. Its icon and words, with no fill or outline. */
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

/** `mono` sets code or a path in the code font. */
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
      {glyph && <StateGlyph state={state} size={13} />}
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
