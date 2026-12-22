// The phone's tab bar, as iOS has it: Inbox with what needs the owner, Tasks, Voice, and More for every other screen.
import { AudioLines, Headset, History, Inbox, ListChecks, MoreHorizontal, Pin, Settings } from "lucide-react";
import type { ReactNode } from "react";
import { store, useApp, voiceModeOn } from "../model/store";
import { Menu, cx, useMenu } from "./common";
import { type Screen, useNeeds } from "./screens";

function Tab({ label, icon, current, badge, dot, detail, menu, onClick }: {
  label: string;
  icon: ReactNode;
  current?: boolean;
  badge?: number;
  /** One of the screens inside has something new or asking, in its tone. */
  dot?: "ask" | "alarm";
  /** What the dot is about, read aloud after the name. */
  detail?: string;
  /** It opens a menu, not a screen. */
  menu?: boolean;
  onClick: (event: React.MouseEvent<HTMLButtonElement>) => void;
}) {
  return (
    <button type="button" className="tabbar__item" aria-current={current ? "page" : undefined} aria-label={badge || detail ? `${label}, ${badge || detail}` : label} aria-haspopup={menu ? "menu" : undefined} onClick={onClick}>
      <span className="tabbar__icon" aria-hidden>
        {icon}
        {badge ? <span className="tabbar__badge num">{badge}</span> : dot && <span className={cx("tabbar__dot", `tone-${dot}`)} />}
      </span>
      <span className="tabbar__label">{label}</span>
    </button>
  );
}

export function TabBar({ screens, onHistory, onChats }: { screens: Screen[]; onHistory: () => void; onChats: () => void }) {
  const route = useApp((s) => s.route);
  const needs = useNeeds();
  const talk = useApp(voiceModeOn);
  const voiceHere = useApp((s) => !!s.voiceMode);
  const voiceOn = useApp((s) => !!s.state.transcription);
  const more = useMenu();
  const tasks = screens.find((x) => x.id === "tasks");
  const others = screens.filter((x) => x.id !== "tasks" && !x.home);
  const asking = others.filter((x) => x.status?.tone === "ask" || x.status?.tone === "alarm");
  const count = (screen: Screen) => screen.status?.text ?? (screen.count ? String(screen.count) : undefined);
  return (
    <nav className="tabbar" aria-label="Screens">
      <Tab
        label="Inbox"
        icon={<Inbox size={22} />}
        current={route.kind === "home"}
        badge={needs}
        onClick={() => {
          onChats();
          document.querySelector(".sidebar__list")?.scrollTo({ top: 0, behavior: "smooth" });
        }}
      />
      {tasks && <Tab label="Tasks" icon={<ListChecks size={22} />} current={route.kind === "tasks" && !route.project} onClick={tasks.run} />}
      {talk && <Tab label="Voice" icon={<AudioLines size={22} />} current={voiceHere} onClick={() => store.startVoiceMode(store.masterTopic)} />}
      <Tab label="More" icon={<MoreHorizontal size={22} />} menu dot={asking.some((x) => x.status?.tone === "alarm") ? "alarm" : asking.length ? "ask" : undefined} detail={asking.length ? `${asking.map((x) => x.label).join(" and ")} ${asking.length === 1 ? "needs" : "need"} attention` : undefined} onClick={more.fromButton} />
      {more.at && (
        <Menu
          at={more.at}
          onClose={more.close}
          items={[
            ...others.map((x) => ({ label: x.label, icon: x.icon(16), badge: count(x), onSelect: x.run })),
            { label: "History", icon: <History size={16} />, onSelect: onHistory },
            ...(voiceOn ? [{ label: "Command mode", icon: <Headset size={16} />, onSelect: () => store.enterCommand() }] : []),
            { label: "Edit pins", icon: <Pin size={16} />, onSelect: () => store.editPins(true) },
            { label: "", separator: true },
            { label: "Settings", icon: <Settings size={16} />, onSelect: () => store.show({ kind: "settings" }) },
          ]}
        />
      )}
    </nav>
  );
}
