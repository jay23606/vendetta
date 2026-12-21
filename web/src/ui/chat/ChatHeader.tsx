// The chat header: avatar, title, team/status metadata, action bar, and overflow menu.
import { ArrowUpRight, AudioLines, ChevronDown, MoreHorizontal, PanelRightClose, PanelRightOpen, Play, RefreshCw, Search, SquareTerminal, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { type AgentPlace, type Topic, sandboxDown, startable, stateLabel } from "../../kit/models";
import { type ChatAction as ShareAction, sharedWith } from "../../kit/sharing";
import { type HistoryEntry } from "../../kit/support";
import { isManager } from "../../kit/teams";
import { type ChatMode, store } from "../../model/store";
import { Button, ChatMark, Chip, DeclaredMark, DeletesIn, GlyphCounts, LimitedWords, Menu, type MenuItem, MutedMark, RELOAD_WORDS, RowHost, Segmented, Spinner, StaleFor, type StateCount, TeamTags, cx, type useMenu } from "../common";
import { SharedMark } from "../Sharing";
import { StartStatus } from "../Start";

export function ChatHeader({
  topic,
  info,
  name,
  provider,
  place,
  away,
  busy,
  starting,
  stoppedEntry,
  can,
  project,
  harnessModel,
  team,
  command,
  beside,
  inspector,
  inspectorRoom,
  chatMode,
  voiceOn,
  finding,
  onToggleFinding,
  menu,
  menuItems,
  barBadge,
  updateLabel,
}: {
  topic?: string;
  info?: Topic;
  name: string;
  provider?: string;
  place?: AgentPlace;
  away?: { id: string; name: string };
  busy?: string;
  starting: boolean;
  stoppedEntry?: HistoryEntry;
  can: (action: ShareAction) => boolean;
  project?: string;
  harnessModel: string;
  team?: { counts: StateCount[]; label: string };
  command?: "column";
  beside?: { onClose?: () => void };
  inspector: boolean;
  inspectorRoom: boolean;
  chatMode: ChatMode;
  voiceOn: boolean;
  finding: string | null;
  onToggleFinding: () => void;
  menu: ReturnType<typeof useMenu>;
  menuItems: MenuItem[];
  barBadge: boolean;
  updateLabel?: string;
}) {
  const shared = info?.shared;
  const nameRow = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  /** The team tag goes beneath the name, into the subtitle, when beside it the whole name would not fit. */
  const [tagBelow, setTagBelow] = useState(false);
  useLayoutEffect(() => {
    const row = nameRow.current;
    const heading = title.current;
    if (!row || !heading) return;
    const measure = () => {
      // The tag wherever it is now: the same width either way.
      const tag = row.parentElement?.querySelector<HTMLElement>(".chat__tag");
      if (!tag) return setTagBelow(false);
      const gap = parseFloat(getComputedStyle(row).columnGap) || 0;
      const others = [...row.children].filter((el): el is HTMLElement => el instanceof HTMLElement && el !== heading && el !== tag).reduce((sum, el) => sum + el.offsetWidth + gap, 0);
      setTagBelow(heading.scrollWidth + gap + tag.offsetWidth + others > row.clientWidth + 0.5);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(row);
    return () => observer.disconnect();
  }, [name, topic]);

  return (
    <header className="chat__head">
      {/* The avatar its row draws: state ring, picture/initials, bottom-right harness chip, muted picture dim. */}
      <ChatMark
        name={name}
        master={info?.master}
        state={info?.state}
        avatar={info?.avatar}
        provider={provider}
        muted={info?.muted}
        dim={!!away || sandboxDown(info?.sandbox) || (!!info?.shared && info.shared.state !== "linked")}
      />
      <div className="chat__title">
        <div className="chat__name" ref={nameRow}>
          <h1 ref={title}>{name}</h1>
          {!tagBelow && <TeamTags topic={topic} opens className="chat__tag" />}
          <SharedMark shared={shared} />
          <DeclaredMark declared={info?.declared} />
          {info?.reloadPending && (
            <span className="chat__chip" role="img" aria-label={RELOAD_WORDS.label} title={RELOAD_WORDS.title}>
              <Chip icon={<RefreshCw size={12} aria-hidden />}>Updating tools</Chip>
            </span>
          )}
          {busy && <Spinner size={13} label={busy} className="chat__busy" />}
          <span className="chat__end">
            {info?.muted && <MutedMark className="chat__muted" />}
          </span>
        </div>
        <p>
          <RowHost place={place} away={away} sandbox={info?.sandbox} />
          {tagBelow && <TeamTags topic={topic} opens className="chat__tag line-tag" />}
          {info ? (
            <>
              {/* For a manager whose team is working, its green ring and team counts say it. */}
              {away ? (
                <span className="chat__state">Unreachable</span>
              ) : info.start ? (
                <StartStatus start={info.start} className="chat__state" />
              ) : !(isManager(info) && info.state === "team_working") && (
                <span className={cx("chat__state", info.state === "limited" && "tone-limit-text")}>{info.state === "limited" ? <LimitedWords resetsMs={info.limitResetsMs} /> : stateLabel[info.state]}</span>
              )}
              {(project || harnessModel) && <span className="chat__project">{[project, harnessModel].filter(Boolean).join(" · ")}</span>}
              <StaleFor staleMs={info.staleMs} className="chat__stale" />
              {!info.start && <DeletesIn deletesMs={info.deletesMs} className="chat__deletes" />}
              {team && team.counts.length > 0 && <GlyphCounts counts={team.counts} label={team.label} />}
              {shared ? <span className="chat__shared">Shared by {shared.by}</span> : sharedWith(info.shares) && <span className="chat__shared">{sharedWith(info.shares)}</span>}
            </>
          ) : (
            <span>Vendetta commands</span>
          )}
        </p>
      </div>
      {command === "column" ? (
        <div className="chat__actions">
          {topic && (
            <Button size="sm" variant="ghost" onClick={() => store.show({ kind: "topic", topic })}>
              Full chat
            </Button>
          )}
          <Button variant="ghost" label="Close agent" icon={<X size={18} />} onClick={() => store.lookAt(undefined)} />
        </div>
      ) : beside ? (
        <div className="chat__actions">
          {topic && (
            <Button size="sm" variant="ghost" icon={<ArrowUpRight size={14} />} onClick={() => store.show({ kind: "topic", topic })}>
              Open chat
            </Button>
          )}
          {beside.onClose && <Button variant="ghost" label="Hide chat" icon={<ChevronDown size={18} />} onClick={beside.onClose} />}
        </div>
      ) : (
        <div className="chat__actions">
          {info?.declared && startable(info.declared) && (
            <Button size="sm" icon={<Play size={14} />} busy={starting} onClick={() => void store.startDeclared(info.declared!.folder, info.declared!.id, name)}>
              Start
            </Button>
          )}
          {stoppedEntry && can("resume") && !away && (
            <Button size="sm" icon={<Play size={14} />} onClick={() => void store.resumeAgent(stoppedEntry)}>
              Start
            </Button>
          )}
          {topic && !info?.start && (
            <Segmented<ChatMode>
              label="View"
              size="sm"
              value={chatMode}
              onChange={(mode) => store.setChatMode(mode)}
              options={[
                { value: "reply", label: "Reply", title: "Your prompts, final replies, questions and approvals" },
                { value: "normal", label: "Normal" },
                { value: "all", label: "All", title: "Every tool call, expanded" },
              ]}
            />
          )}
          {voiceOn && can("send") && !info?.start && !away && <Button variant="ghost" label="Voice mode" icon={<AudioLines size={18} />} onClick={() => store.startVoiceMode(topic)} />}
          <Button variant="ghost" label="Search in chat" icon={<Search size={18} />} onClick={onToggleFinding} pressed={finding !== null} />
          {topic && !inspector && !away && <Button variant="ghost" label="View terminal" icon={<SquareTerminal size={18} />} onClick={() => store.inspect(topic)} />}
          {topic && inspectorRoom && (
            <Button
              variant="ghost"
              label={inspector ? "Hide details" : "Show details"}
              icon={inspector ? <PanelRightClose size={18} /> : <PanelRightOpen size={18} />}
              pressed={inspector}
              onClick={() => store.toggleInspector()}
            />
          )}
          <span className="chat__more-wrap">
            <Button variant="ghost" label={barBadge ? "More (1 update available)" : "More"} icon={<MoreHorizontal size={18} />} onClick={menu.fromButton} />
            {barBadge && (
              <span className="more-badge" title={updateLabel} aria-hidden>1</span>
            )}
          </span>
        </div>
      )}
      {menu.at && <Menu items={menuItems} at={menu.at} onClose={menu.close} />}
    </header>
  );
}
