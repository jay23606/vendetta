// The `usage` element: the app's usage summary, the Master's plan limits; it opens the usage dialog.
import { useCallback, useMemo, useState, useSyncExternalStore } from "react";
import { type AgentInfo, shortLimit } from "../../kit/usage";
import { store, useApp } from "../../model/store";
import { providerName } from "../common";
import { Meter, UsageDialog } from "../Usage";

const REREAD_MS = 120_000;

/** The one read of the Master's plan, whoever shows it: on while something does, and what it last said. */
let plan: { topic: string; info?: AgentInfo } | undefined;
let timer: ReturnType<typeof setInterval> | undefined;
const watching = new Set<() => void>();

function watchPlan(topic: string, changed: () => void) {
  watching.add(changed);
  if (!timer || plan?.topic !== topic) {
    clearInterval(timer);
    if (plan?.topic !== topic) plan = { topic };
    const read = async () => {
      const result = await store.agentInfo(topic, true);
      if (!("info" in result) || plan?.topic !== topic) return;
      plan = { topic, info: result.info };
      for (const tell of watching) tell();
    };
    void read();
    timer = setInterval(read, REREAD_MS);
  }
  return () => {
    watching.delete(changed);
    if (watching.size) return;
    clearInterval(timer);
    timer = undefined;
  };
}

/** The Master's plan usage, read again every two minutes while linked; none until it has been read. */
export function useMasterUsage(): { topic?: string; info?: AgentInfo } {
  const topics = useApp((s) => s.state.topics);
  const topic = useMemo(() => (topics ? store.masterTopic : undefined), [topics]);
  const linked = useApp((s) => s.link.kind === "online");
  const watch = useCallback((changed: () => void) => (topic && linked ? watchPlan(topic, changed) : () => {}), [topic, linked]);
  const info = useSyncExternalStore(watch, () => (plan?.topic === topic ? plan?.info : undefined));
  return { topic, info };
}

export function UsagePart() {
  const { topic, info } = useMasterUsage();
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  if (!info || !topic) return null;
  const limits = info.limits.slice(0, 2);
  return (
    <>
      <button type="button" className="dash-strip__part dash-usage" onClick={() => setOpen(true)} aria-label="Usage">
        <span className="dash-strip__label">{providerName(info.provider)}</span>
        {limits.length ? (
          limits.map((limit, index) => {
            const percent = Math.round(limit.usedPercent);
            return (
              <span key={`${limit.name}-${index}`} className="dash-usage__limit">
                <Meter percent={percent} label={limit.name} text={`${percent}% used`} />
                <span className="num">{percent}%</span>
                <span className="dash-strip__faint">{shortLimit(limit)}</span>
              </span>
            );
          })
        ) : (
          <span className="dash-strip__faint">{info.supported ? "No limits recorded" : "Usage not readable"}</span>
        )}
      </button>
      {open && <UsageDialog topic={topic} onClose={close} />}
    </>
  );
}
