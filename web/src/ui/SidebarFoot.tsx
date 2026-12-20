// The sidebar's foot: every screen (Usage, Resources, Apps, Tasks and the rest, with their figures and badges), Settings, and the plan's usage meters.
import { Settings } from "lucide-react";
import { useCallback, useState } from "react";
import { shortLimit } from "../kit/usage";
import { store, useApp } from "../model/store";
import { cx, providerName } from "./common";
import { useMasterUsage } from "./plugin/UsagePart";
import { HintChip, useActionKey, useHint } from "./shortcuts";
import { type Screen, NavStatus } from "./screens";
import { Meter, UsageDialog } from "./Usage";

/** A screen in the foot: its icon, name and figure; its key in the tooltip, and as a chip while Alt is held. */
function FootScreen({ screen }: { screen: Screen }) {
  const key = useActionKey(screen.id);
  const chip = useHint(screen.id);
  const detail = screen.status ? screen.status.text : screen.count ? String(screen.count) : undefined;
  return (
    <button
      type="button"
      className={cx("foot-item", screen.current && "is-current")}
      data-action={screen.id}
      aria-label={detail ? `${screen.label}, ${detail}` : screen.label}
      aria-current={screen.current ? "page" : undefined}
      title={key ? `${screen.label} (${key})` : screen.label}
      onClick={screen.run}
    >
      <span className="foot-item__icon" aria-hidden>{screen.icon(13)}</span>
      {screen.label}
      {screen.status ? <NavStatus status={screen.status} className="foot-item__count" /> : !!screen.count && <span className="foot-item__count num" aria-hidden>{screen.count}</span>}
      {chip && <HintChip keys={chip} />}
    </button>
  );
}

/** Settings: the same entry as a screen, current on its own route. */
function FootSettings() {
  const key = useActionKey("settings");
  const chip = useHint("settings");
  const current = useApp((s) => s.route.kind === "settings");
  return (
    <button
      type="button"
      className={cx("foot-item", current && "is-current")}
      data-action="settings"
      aria-label="Settings"
      aria-current={current ? "page" : undefined}
      title={key ? `Settings (${key})` : "Settings"}
      onClick={() => store.show({ kind: "settings" })}
    >
      <Settings size={14} aria-hidden />
      {chip && <HintChip keys={chip} />}
    </button>
  );
}

export function SidebarFoot({ screens }: { screens: Screen[] }) {
  const { topic, info } = useMasterUsage();
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const limits = info?.limits.slice(0, 2) ?? [];
  return (
    <footer className="sidebar__foot">
      <nav className="sidebar__screens" aria-label="Screens">
        {screens.map((screen) => (
          <FootScreen key={screen.id} screen={screen} />
        ))}
        <FootSettings />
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
