// The sidebar's foot: Tasks, Calendar, Schedules and Settings, and the plan's usage meters.
import { Settings } from "lucide-react";
import { useCallback, useState } from "react";
import { shortLimit } from "../kit/usage";
import { store } from "../model/store";
import { cx, providerName } from "./common";
import { useMasterUsage } from "./plugin/UsagePart";
import { type Screen, NavStatus } from "./screens";
import { Meter, UsageDialog } from "./Usage";

const FOOT = ["tasks", "calendar", "schedules"];

export function SidebarFoot({ screens }: { screens: Screen[] }) {
  const shown = FOOT.flatMap((id) => screens.filter((s) => s.id === id));
  const { topic, info } = useMasterUsage();
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const limits = info?.limits.slice(0, 2) ?? [];
  return (
    <footer className="sidebar__foot">
      <nav className="sidebar__screens" aria-label="Screens">
        {shown.map((screen) => (
          <button key={screen.id} type="button" className={cx("foot-item", screen.current && "is-current")} data-action={screen.id} aria-current={screen.current ? "page" : undefined} onClick={screen.run}>
            {screen.label}
            {screen.status ? <NavStatus status={screen.status} className="foot-item__count" /> : !!screen.count && <span className="foot-item__count num">{screen.count}</span>}
          </button>
        ))}
        <button type="button" className="foot-item" data-action="settings" aria-label="Settings" title="Settings" onClick={() => store.show({ kind: "settings" })}>
          <Settings size={14} aria-hidden />
        </button>
      </nav>
      {info && topic && limits.length > 0 && (
        <button type="button" className="foot-usage" aria-label="Usage" onClick={() => setOpen(true)}>
          <span className="foot-usage__name">{providerName(info.provider)}</span>
          {limits.map((limit, index) => {
            const percent = Math.round(limit.usedPercent);
            return (
              <span key={`${limit.name}-${index}`} className="foot-usage__limit">
                <Meter percent={percent} label={limit.name} text={`${percent}% used`} />
                <span className="num">{percent}%</span>
                <span className="foot-usage__faint">{shortLimit(limit)}</span>
              </span>
            );
          })}
        </button>
      )}
      {open && topic && <UsageDialog topic={topic} onClose={close} />}
    </footer>
  );
}
