// The home list: Master, projects and their agents, history, and search. Its rows
// and dialogs are TopicRow, HistoryRow, NewAgentDialog, AddToManagerDialog, and PinsDialog.
import { ArrowLeft, AudioLines, CheckCheck, Headset, ChevronRight, History, Inbox, MailOpen, CalendarClock, Layers, ChevronDown, Folder, ListChecks, MoreHorizontal, Pin, PinOff, Plus, Search, Settings, SquareCheck, SquarePen, Trash2, UserRoundMinus, UserRoundPlus, UsersRound, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import * as chat from "../kit/chatState";
import { type MessageResults, type SearchScope, INITIAL_SCOPE, NO_MESSAGES, SCOPES, findsMessages, findsTitles, searchMessages, searchPrompt, searchable } from "../kit/search";
import { type HistoryEntry, historyMatches, shownEntry, unmutedFirst } from "../kit/support";
import { type FileNeed, type ProjectSummary, COUNTED_STATES, fileNeedSpoken, fileNeedTag, homeTree, projectSummaries } from "../kit/projects";
import type { SectionKind } from "../kit/lists";
import { arrangeProjects, flatTopics, useSections } from "./sections";
import { countIn } from "../kit/tasks";
import { between, foldTeams, inTeams } from "../kit/teams";
import { relative } from "../kit/time";
import { routePath, store, useApp, useVersion, voiceModeOn } from "../model/store";
import { ConnectionBanner } from "./Bars";
import { Button, type Confirmation, ConfirmDialog, Empty, Menu, SandboxMark, Segmented, TeamTags, SkeletonRows, cx, useMenu, StateGlyph, projectColorItem, useBoardColors, useColorTarget, useDark, useProjectColor } from "./common";
import { usePhone } from "./viewport";
import { usePullToRefresh } from "./touch";
import { ProjectName, useSharedStart } from "./Sharing";
import { groupTitle } from "../kit/sharing";
import { AddToManagerDialog } from "./AddToManagerDialog";
import { useFlip } from "./flip";
import { HistoryRow, HistoryList } from "./HistoryRow";
import { NewAgentDialog } from "./NewAgentDialog";
import { NewChat } from "./NewChat";
import { PinsDialog } from "./PinsDialog";
import { highlight, siblingsOf, teamProps, TopicRow } from "./TopicRow";
import { chatTarget, deleteConfirmation, removeFromManager, resumeConfirmation } from "./chatActions";
import { HintChip, revealList, useActionKey, useHint, useShortcut } from "./shortcuts";
import { type Screen, ScreenKeys, useScreens } from "./screens";
import { SidebarFoot } from "./SidebarFoot";

type Tab = "chats" | "history";

/** How the chat list groups: by what it needs from the owner, or by project as the tree always has. */
export type ListBy = "state" | "project";

/** Which counts a narrow place keeps, in the order it gives them up: exited first, then all but what needs the owner. */

/**
 * A project's chat count, faint, and the one state mark that matters most (what needs the
 * owner first), whether it is open or folded. The label and tooltip say every count.
 */
function StateCounts({ summary, className, collapsed = false }: { summary?: ProjectSummary; className?: string; collapsed?: boolean }) {
  if (!summary) return null;
  // A folded project hides its rows: the figure tells how many of its agents are working.
  const running = (summary.counts.running ?? 0) + (summary.counts.team_working ?? 0);
  const urgent = COUNTED_STATES.find((state) => summary.counts[state]);
  const total = COUNTED_STATES.reduce((sum, state) => sum + (summary.counts[state] ?? 0), 0) + summary.exited;
  return (
    <span className={cx("state-counts", className)} role="img" aria-label={summary.spoken} title={summary.spoken}>
      {total > 0 && (
        <span className="num project__total" aria-hidden>
          {total}
        </span>
      )}
      {urgent && <StateGlyph state={urgent} size={9} />}
      {collapsed && running > 0 && (
        <span className="project__running num" title={`${running} running`} aria-hidden>
          <StateGlyph state="running" size={7} />
          {running}
        </span>
      )}
    </span>
  );
}

/** Starts an agent or a manager in this project, from right where it is listed. */
function NewHere({ project, group, onNewAgent, className }: { project: string; group?: chat.TreeSection["group"]; onNewAgent: (project: string) => void; className?: string }) {
  // A shared project's agents start at its sharer's, and not while they are out of reach.
  const shared = useSharedStart(group);
  if (!shared.own && !shared.start) return null;
  const start = shared.own ? () => onNewAgent(project) : shared.start!;
  return (
    <button type="button" className={cx("icon-button", "project__new", className)} onClick={start} aria-label={`Start an agent in ${project}`} title={`New agent or manager in ${project}`}>
      <Plus size={15} aria-hidden />
    </button>
  );
}

/** A project's task and schedule buttons, when it has any. */
function ProjectLinks({ project }: { project: string }) {
  const scheduled = useApp((s) => s.schedules?.schedules.filter((x) => x.tmuxSession === project).length ?? 0);
  const todos = useApp((s) => countIn(s.tasks, project));
  return (
    <>
      {todos > 0 && (
        <a className="project__link num" href={`#/${routePath({ kind: "tasks", project })}`} aria-label={`${project} tasks, ${todos}`} title={`${project} tasks`}>
          <ListChecks size={14} aria-hidden />
          {todos}
        </a>
      )}
      {scheduled > 0 && (
        <a className="project__link num" href={`#/${routePath({ kind: "schedules", project })}`} aria-label={`${project} schedules, ${scheduled}`} title={`${project} schedules`}>
          <CalendarClock size={14} aria-hidden />
          {scheduled}
        </a>
      )}
    </>
  );
}

/** A project's actions: open it, pin it, start an agent there, its tasks, its colour. */
function useProjectMenu(project: string, pinned: boolean, onNewAgent: (project: string) => void, group?: chat.TreeSection["group"]) {
  const menu = useMenu();
  const shared = useSharedStart(group);
  const start = shared.own ? () => onNewAgent(project) : shared.start;
  const personalHub = useApp((s) => s.state.personalHub);
  const color = useProjectColor(project);
  const target = useColorTarget(group, project);
  const dark = useDark();
  const layer = menu.at && (
    <Menu
      at={menu.at}
      onClose={menu.close}
      items={[
        { label: "Open project", icon: <Folder size={15} />, onSelect: () => store.show({ kind: "project", project }) },
        // Every chat the project shows, its teams wherever they run included.
        ...(store.hasUnread({ projects: [project] }) ? [{ label: "Mark as read", icon: <MailOpen size={15} />, onSelect: () => void store.markReadAll({ projects: [project] }) }] : []),
        { label: pinned ? "Unpin project" : "Pin project", icon: pinned ? <PinOff size={15} /> : <Pin size={15} />, onSelect: () => store.pinProject(project, !pinned) },
        ...(start ? [{ label: "New agent here", icon: <Plus size={15} />, onSelect: start }] : []),
        ...(personalHub ? [{ label: "Project tasks", icon: <ListChecks size={15} />, onSelect: () => store.show({ kind: "tasks", project }) }] : []),
        // A shared project's colour is its sharer's.
        ...(target ? [projectColorItem(target, color, dark)] : []),
      ]}
    />
  );
  return { menu, layer };
}

function ProjectHeader({ section, summary, collapsed, focus, pinned, onNewAgent }: { section: chat.TreeSection; summary?: ProjectSummary; collapsed: boolean; /** What the list follows, for a hand fold to hold against. */ focus: string; pinned: boolean; onNewAgent: (project: string) => void }) {
  const { menu, layer } = useProjectMenu(section.title, pinned, onNewAgent, section.group);
  const current = useApp((s) => s.route.kind === "project" && s.route.project === section.title);
  const follow = useApp((s) => s.followProjects);
  const flip = () => (follow ? store.setProjectOpen(section.id, collapsed, focus) : store.toggleProject(section.id));
  return (
    <div className={cx("project", current && "is-current")} data-project={section.title} onContextMenu={menu.fromContext}>
      {/* The chevron folds or unfolds on its own; the header opens the project, or folds/unfolds it when already open. */}
      <button
        type="button"
        className="project__fold"
        aria-expanded={!collapsed}
        aria-label={collapsed ? `Show ${section.title}'s agents` : `Hide ${section.title}'s agents`}
        title={collapsed ? `Show ${section.title}'s agents` : `Hide ${section.title}'s agents`}
        onClick={flip}
      >
        <ChevronDown size={14} className={cx("project__chevron", collapsed && "is-folded")} aria-hidden />
      </button>
      <button
        type="button"
        className="project__open"
        aria-current={current ? "page" : undefined}
        title={current ? (collapsed ? `Show ${section.title}'s agents` : `Hide ${section.title}'s agents`) : `Open ${section.title}`}
        onClick={() => {
          if (current) return flip();
          if (collapsed && !follow) store.toggleProject(section.id);
          store.show({ kind: "project", project: section.title });
        }}
      >
        <ProjectName title={section.title} group={section.group} className="project__name" />
        {pinned && <Pin size={11} className="project__pin" aria-label="Pinned" />}
        {summary?.fileNeed && <FileNeedTag need={summary.fileNeed} />}
        {section.group?.sandbox && <SandboxMark sandbox={section.group.sandbox} named={false} className="project__sandbox" />}
        <StateCounts summary={summary} className="project__counts" collapsed={collapsed} />
      </button>
      <ProjectLinks project={section.title} />
      <NewHere project={section.title} group={section.group} onNewAgent={onNewAgent} />
      <button type="button" className="icon-button project__more" onClick={menu.fromButton} aria-label={`Actions for ${section.title}`} aria-haspopup="menu">
        <MoreHorizontal size={15} />
      </button>
      {layer}
    </div>
  );
}

/** What a project's vendetta.toml needs, beside its name wherever the project is listed. */
function FileNeedTag({ need }: { need: FileNeed }) {
  return (
    <span className={cx("team-tag", "file-need", need === "invalid" && "is-alarm")} title={fileNeedSpoken(need)}>
      {fileNeedTag(need)}
    </span>
  );
}

/** Every project's agents counted by state, exited chats and history's exited conversations included. */
function useSummaries() {
  const state = useApp((s) => s.view);
  const history = useApp((s) => s.history);
  const online = useApp((s) => s.link.kind === "online");
  useEffect(() => {
    // Exited conversations come from history: the counts wait for it.
    if (online && !store.history && !store.historyLoading) store.refreshHistory();
  }, [online]);
  const files = useApp((s) => s.projectFiles);
  // Every project home lists, in this order, each chat once under its manager when shown.
  const all = useMemo(() => homeTree(state), [state]);
  const summaries = useMemo(() => projectSummaries(state, all, history ?? [], files), [state, all, history, files]);
  return { all, summaries, history: history ?? [], files };
}

function ChatsList({ by, query, scope, onNewAgent, onResume, onConfirm }: { by: ListBy; query: string; scope: SearchScope; onNewAgent: (p?: string) => void; onResume: (e: HistoryEntry) => void; onConfirm: (c: Confirmation) => void }) {
  const s = useVersion();
  const state = s.view;
  const { all: home, summaries: allSummaries, history, files } = useSummaries();
  const route = s.route;
  const selected = route.kind === "topic" ? route.topic : undefined;
  const searching = searchable(query);
  const titles = !searching || findsTitles(scope);
  // All agents (live and exited) stay in one unified list; status dot distinguishes them.
  const rawTree = useMemo(
    () => chat.tree(state, titles ? query : "", true, { once: true, dropEmpty: searching && titles }),
    [state, titles, searching, query, s.state.pinned, home],
  );
  // By project: the kit's order, Needs you first in each project, snoozed and settled chats in folded sections after them.
  const projectSections = useSections("project");
  const { tree, away } = useMemo(() => (searching ? { tree: rawTree, away: [] } : arrangeProjects(state, rawTree, projectSections)), [searching, state, rawTree, projectSections]);
  // A project's header counts the chats it lists: snoozed and settled ones are in their own sections.
  const summaries = useMemo(() => (searching ? allSummaries : projectSummaries(state, tree, history, files)), [searching, allSummaries, state, tree, history, files]);
  // By its section: two projects may share a name, as on two workers.
  const summaryOf = useMemo(() => new Map(summaries.map((p) => [p.section?.id ?? p.name, p])), [summaries]);
  // Titles filter as the owner types; messages wait for a pause, and a newer query cancels them.
  const [found, setFound] = useState<MessageResults>(NO_MESSAGES);
  useEffect(() => searchMessages(() => store.view, query, scope, setFound), [query, scope]);
  const scanning = searching && findsMessages(scope);
  const hits = scanning ? found.hits : [];
  // Exited conversations without a chat, ready to resume; one whose chat is listed is found as its chat.
  const exited = searching
    ? unmutedFirst((s.history ?? []).filter((e) => e.exited && historyMatches(e, query) && !(e.topic && s.state.topics[e.topic])))
        .slice(0, 20)
        .map((e) => shownEntry(e, s.resuming, s.state.topics))
    : [];
  // Exited conversations come from history; until it has loaded, the search is not done.
  const searchingHistory = searching && !s.history && !s.historyError && s.isOnline;
  useEffect(() => {
    // Searching also finds exited conversations, such as a paused coach.
    if (searching && !s.history && s.isOnline) store.refreshHistory();
  }, [searching, s]);
  const empty = chat.noAgents(rawTree) && !query;
  // By state lists every chat once, in its band; a search lists matches under their projects.
  const grouped = by === "state" && !searching;
  const kitSections = useSections("state");
  const listed = useMemo(
    () =>
      grouped
        ? kitSections.sections
            .map((section) => ({ ...section, topics: flatTopics(state, section) }))
            .filter((section) => section.topics.length > 0)
        : [],
    [grouped, kitSections, state],
  );
  // By project's trailing Snoozed and Settled, flat as By state lists them.
  const awayListed = useMemo(
    () =>
      !grouped && !searching
        ? away
            .map((section) => ({ ...section, topics: flatTopics(state, section) }))
            .filter((section) => section.topics.length > 0)
        : [],
    [grouped, searching, away, state],
  );
  const [opened, setOpened] = useState<SectionKind[]>([]);
  const bandOpen = (band: { kind: SectionKind; folded: boolean; topics: { topic: { id: string } }[] }) =>
    !band.folded || opened.includes(band.kind) || band.topics.some((t) => t.topic.id === selected);
  // The project on screen takes the tree; with none on screen every project is a header. A hand fold lasts while the focus stays.
  const shownProject = route.kind === "project" ? route.project : undefined;
  const focusIds = new Set(tree.sections.filter((section) => (selected ? section.topics.some((t) => t.id === selected) : section.title === shownProject && !!shownProject)).map((section) => section.id));
  const focus = [...focusIds].sort().join("|");
  useEffect(() => store.dropStaleOverride(focus), [focus]);
  const follow = s.followProjects;
  const folded = (section: chat.TreeSection) => {
    if (query) return false;
    if (!follow) return s.collapsedProjects.includes(section.id);
    const held = s.projectOverride.focus === focus ? s.projectOverride.open[section.id] : undefined;
    return held === undefined ? !focusIds.has(section.id) : !held;
  };
  // Folded teams show only their managers, but a search shows every match.
  const filtering = !!query.trim();
  // A project's chats beneath it, whatever checkout or worktree each runs in.
  const shownRows = useMemo(
    () => new Map(tree.sections.map((section) => [section.id, foldTeams(section.rows, filtering ? [] : s.foldsNow())])),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tree, filtering, s.foldedTeams, s.dragging],
  );
  const rowsOf = (section: chat.TreeSection) => shownRows.get(section.id)?.rows ?? section.rows;
  const limitOf = (section: chat.TreeSection) => {
    if (searching || s.projectLimit <= 0) return rowsOf(section).length;
    // Following the screen, its project lists every agent: the others are folded.
    if (follow && focusIds.has(section.id)) return rowsOf(section).length;
    // The chat on screen is always listed, past the limit too.
    return Math.max(s.projectLimit, rowsOf(section).findIndex((row) => row.topic.id === selected) + 1);
  };
  /** The agents' rows as listed, for choosing a range of them. */
  const order = useRef<string[]>([]);
  order.current = grouped
    ? listed.flatMap((b) => (bandOpen(b) ? b.topics.map((t) => t.topic.id) : []))
    : titles ? [...tree.sections.flatMap((section) => (folded(section) ? [] : rowsOf(section).slice(0, limitOf(section)).map((row) => row.topic.id))), ...awayListed.flatMap((b) => (bandOpen(b) ? b.topics.map((t) => t.topic.id) : []))] : [];
  const anchor = useRef<string>(undefined);
  const pick = useCallback((topic: string, event: React.MouseEvent) => {
    if (event.shiftKey && anchor.current) return store.select(between(order.current, anchor.current, topic), true);
    store.select([topic], !store.selection?.includes(topic));
    anchor.current = topic;
  }, []);
  const band = (sect: (typeof listed)[number]) => {
    const { kind, title, topics } = sect;
    const open = bandOpen(sect);
    const folding = sect.folded;
    return (
      <section key={sect.id} className="band" aria-label={title} data-band={kind}>
        {folding ? (
          <button type="button" className="band__head is-fold" aria-expanded={open} onClick={() => setOpened(open ? opened.filter((b) => b !== kind) : [...opened, kind])}>
            <ChevronRight size={12} className={cx("band__chevron", open && "is-open")} aria-hidden />
            {title}
            <span className="band__count num">{topics.length}</span>
          </button>
        ) : (
          <h2 className="band__head">
            {title}
            <span className="band__count num">{topics.length}</span>
          </h2>
        )}
        {open &&
          topics.map(({ topic, lead }) => (
            <TopicRow key={topic.id} topic={topic} lead={lead} title={topic.title} selected={selected === topic.id} onConfirm={onConfirm} query={query} onPick={pick} by="state" {...teamProps(undefined, false)} />
          ))}
      </section>
    );
  };
  return (
    <div className="list" aria-busy={scanning && found.query !== query}>
      {hits.length > 0 && (
        <>
          <div className="list__label">Messages</div>
          {hits.map((hit) => (
            <a key={`${hit.topic}-${hit.message.id}`} className="hit" href={hit.topic ? `#/topic/${encodeURIComponent(hit.topic)}` : "#/root"}>
              <span className="hit__top">
                <span className="hit__chat">
                  <span className="hit__name">{hit.topic && state.topics[hit.topic]?.master ? "Master" : chat.displayName(state, hit.topic)}</span>
                </span>
                <span className="num muted">{relative(hit.message.ts)}</span>
              </span>
              <span className="hit__text">
                <TeamTags topic={hit.topic} className="line-tag" />
                {highlight(hit.snippet, found.query)}
              </span>
            </a>
          ))}
        </>
      )}
      {titles && tree.master && (
        <TopicRow topic={tree.master} title="Master" selected={selected === tree.master.id} onConfirm={onConfirm} query={query} />
      )}
      {titles && grouped && listed.map(band)}
      {titles &&
        !grouped &&
        tree.sections.map((section) => {
          const hidden = folded(section);
          const limit = limitOf(section);
          return (
            <section key={section.id} className="group" aria-label={section.title} data-flip={`group:${section.id}`}>
              <ProjectHeader section={section} summary={summaryOf.get(section.id)} collapsed={hidden} focus={focus} pinned={s.state.pinned.projects.includes(section.title)} onNewAgent={onNewAgent} />
              {!hidden &&
                (() => {
                  const visible = rowsOf(section).slice(0, limit);
                  return visible
                    .map((r) => ({ ...r, key: chat.rowKey(r) }))
                    .map((r, at) => {
                      const { topic, depth, above, key } = r;
                      const siblings = !filtering ? siblingsOf(visible, at) : undefined;
                      return (
                        <TopicRow
                          key={key}
                          above={above?.join("\n")}
                          topic={topic}
                          title={topic.title}
                          selected={selected === topic.id}
                          onConfirm={onConfirm}
                          query={query}
                          depth={depth}
                          siblings={siblings}
                          // Its project's header marks the sandbox: a member from another project keeps its own.
                          onPick={pick}
                          {...teamProps(shownRows.get(section.id)?.teams.get(topic.id), !filtering)}
                        />
                      );
                    });
                })()}
              {/* Opens the project's page with all of its agents instead of expanding the sidebar in place. */}
              {!hidden && rowsOf(section).length > limit && (
                <a className="see-all" href={`#/${routePath({ kind: "project", project: section.title })}`}>
                  <Layers size={15} aria-hidden /> See all {new Set(section.topics.map((t) => t.id)).size} agents
                </a>
              )}
            </section>
          );
        })}
      {titles && !grouped && awayListed.map(band)}
      {exited.length > 0 && (
        <>
          <div className="list__label">Exited</div>
          {exited.map((e) => (
            <HistoryRow key={e.id} entry={e} onResume={onResume} onConfirm={onConfirm} query={query} />
          ))}
        </>
      )}
      {searchingHistory && <SkeletonRows count={2} label="Searching history" />}
      {searching && !searchingHistory && !hits.length && !exited.length && !tree.master && !tree.sections.length && <Empty title="No matches">Nothing matches "{query}".</Empty>}
      {empty &&
        (!state.epoch && s.link.kind !== "online" ? (
          <SkeletonRows count={5} />
        ) : (
          <Empty
            title="No agents yet"
            action={
              <Button variant="primary" icon={<Plus size={16} />} onClick={() => onNewAgent()}>
                New agent
              </Button>
            }
          >
            Start one, or resume one from History.
          </Empty>
        ))}
    </div>
  );
}

/** What the owner can do with the agents chosen on the chat list. */
function SelectionBar({ chosen, onNewManager, onAddTo, onConfirm }: { chosen: readonly string[]; onNewManager: (members: string[]) => void; onAddTo: (members: string[]) => void; onConfirm: (c: Confirmation) => void }) {
  const state = useApp((s) => s.state);
  // Chats that went away are no longer chosen.
  const ids = chosen.filter((id) => state.topics[id]);
  const { members, managers } = inTeams(state, ids);
  return (
    <div className="selection-bar" role="toolbar" aria-label="Selected agents">
      <div className="selection-bar__head">
        <span className="selection-bar__count num" role="status">
          {ids.length ? `${ids.length} selected` : "Select agents"}
        </span>
        <Button variant="ghost" size="sm" onClick={() => store.endSelecting()}>
          Done
        </Button>
      </div>
      <div className="selection-bar__actions">
        <Button size="sm" icon={<UsersRound size={14} />} onClick={() => onNewManager(ids)}>
          New Manager
        </Button>
        <Button size="sm" icon={<UserRoundPlus size={14} />} disabled={!ids.length} onClick={() => onAddTo(ids)}>
          Add to Manager…
        </Button>
        {(members.length > 0 || managers.length > 0) && (
          <Button size="sm" icon={<UserRoundMinus size={14} />} onClick={() => removeFromManager(ids, onConfirm)}>
            Remove from Manager
          </Button>
        )}
        {/* A chosen manager's team with it, wherever it runs. */}
        <Button size="sm" icon={<MailOpen size={14} />} disabled={!store.hasUnread({ chats: ids })} onClick={() => store.markReadAll({ chats: ids }) > 0 && store.endSelecting()}>
          Mark as Read
        </Button>
        <Button size="sm" variant="danger" icon={<Trash2 size={14} />} disabled={!ids.length} onClick={() => onConfirm(deleteChosen(ids))}>
          Delete
        </Button>
      </div>
    </div>
  );
}

/** The phone's tab bar, as iOS has it: Inbox with what needs the owner, Tasks, Voice, and More for the rest. */
function TabBar({ screens, onNewAgent, onSelect, onHistory, onConfirm, onChats }: { screens: Screen[]; onNewAgent: () => void; onSelect: () => void; onHistory: () => void; onConfirm: (c: Confirmation) => void; onChats: () => void }) {
  const route = useApp((s) => s.route);
  // As many as the list's Needs you holds.
  const needs = useSections("state").sections.find((x) => x.kind === "needs_you")?.count ?? 0;
  const talk = useApp(voiceModeOn);
  const voiceHere = useApp((s) => !!s.voiceMode);
  const voiceOn = useApp((s) => !!s.state.transcription);
  const unread = useApp((s) => s.unreadChats());
  const more = useMenu();
  const tasks = screens.find((x) => x.id === "tasks");
  const others = screens.filter((x) => x.id !== "tasks" && !x.home);
  const tab = (label: string, icon: React.ReactNode, props: { current?: boolean; badge?: number; onClick: (e: React.MouseEvent<HTMLButtonElement>) => void; pressed?: boolean }) => (
    <button key={label} type="button" className="tabbar__item" aria-current={props.current ? "page" : undefined} aria-label={props.badge ? `${label}, ${props.badge}` : label} aria-haspopup={props.pressed ? "menu" : undefined} onClick={props.onClick}>
      {icon}
      <span className="tabbar__label">{label}</span>
      {!!props.badge && (
        <span className="tabbar__badge num" aria-hidden>
          {props.badge}
        </span>
      )}
    </button>
  );
  return (
    <div className="tabbar">
      <nav className="tabbar__bar" aria-label="Screens">
        {tab("Inbox", <Inbox size={20} />, { current: route.kind === "home", badge: needs, onClick: () => {
          onChats();
          document.querySelector(".sidebar__list")?.scrollTo({ top: 0, behavior: "smooth" });
        } })}
        {tasks && tab("Tasks", <ListChecks size={20} />, { current: route.kind === "tasks" && !route.project, onClick: tasks.run })}
        {talk && tab("Voice", <AudioLines size={20} />, { current: voiceHere, onClick: () => store.startVoiceMode(store.masterTopic) })}
        {tab("More", <MoreHorizontal size={20} />, { pressed: true, onClick: more.fromButton })}
      </nav>
      <button type="button" className="tabbar__compose" aria-label="New agent" onClick={onNewAgent}>
        <SquarePen size={20} />
      </button>
      {more.at && (
        <Menu
          at={more.at}
          onClose={more.close}
          items={[
            ...others.map((x) => ({ label: x.label, icon: x.icon(15), onSelect: x.run })),
            { label: "History", icon: <History size={15} />, onSelect: onHistory },
            { label: "Select agents", icon: <SquareCheck size={15} />, onSelect: onSelect },
            ...(voiceOn ? [{ label: "Command mode", icon: <Headset size={15} />, onSelect: () => store.enterCommand() }] : []),
            ...(unread > 0
              ? [
                  {
                    label: "Mark all as read",
                    icon: <CheckCheck size={15} />,
                    onSelect: () =>
                      onConfirm({
                        title: "Mark all as read?",
                        message: unread === 1 ? "Mark 1 chat as read." : `Mark ${unread} chats as read.`,
                        confirm: "Mark as read",
                        onConfirm: () => void store.markAllRead(),
                      }),
                  },
                ]
              : []),
            { label: "Edit pins", icon: <Pin size={15} />, onSelect: () => store.editPins(true) },
            { label: "", separator: true },
            { label: "Settings", icon: <Settings size={15} />, onSelect: () => store.show({ kind: "settings" }) },
          ]}
        />
      )}
    </div>
  );
}

/** Distance in layout pixels from the top of `root` to `el`, ignoring WAAPI transforms. */
function offsetIn(el: HTMLElement, root: HTMLElement): number {
  let y = 0;
  let at: HTMLElement | null = el;
  while (at && at !== root && root.contains(at)) {
    y += at.offsetTop;
    at = at.offsetParent as HTMLElement | null;
  }
  return y;
}

export function Sidebar() {
  const personalHub = useApp((s) => s.state.personalHub);
  const link = useApp((s) => s.link);
  const route = useApp((s) => s.route);
  const phone = usePhone();
  const voiceOn = useApp((s) => s.state.transcription);
  const talkOn = useApp(voiceModeOn);
  // Projects' colours: read once online, and again when a listed project has none yet.
  const colors = useBoardColors();
  const uncolored = useApp((s) => Object.values(s.state.groups).filter((g) => !colors.has(groupTitle(g))).length);
  useEffect(() => {
    if (link.kind === "online") store.readColors();
  }, [link.kind, uncolored]);
  const [query, setQueryText] = useState("");
  // Each search starts on titles; clearing it forgets a picked scope.
  const [scope, setScope] = useState<SearchScope>(INITIAL_SCOPE);
  const setQuery = (value: string) => {
    setQueryText(value);
    if (!value) setScope(INITIAL_SCOPE);
  };
  const [tab, setTabState] = useState<Tab>("chats");
  const by = useApp((s) => s.listBy);
  const rowSize = useApp((s) => s.rowSize);
  const setBy = (value: ListBy) => store.setListBy(value);
  const screens = useScreens();
  const [newAgent, setNewAgent] = useState<{ project?: string; members?: string[]; manager?: boolean } | null>(null);
  const [addingTo, setAddingTo] = useState<string[] | null>(null);
  const pins = useApp((s) => s.pinsOpen);
  const selection = useApp((s) => s.selection);
  const [confirm, setConfirm] = useState<Confirmation>();
  const search = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // Chats and projects that change places glide there, as on iOS.
  useFlip(list);
  // The list shows where the app is: the chat on screen unfolded and scrolled to;
  // back home on a phone, the chat it came from in view.
  const shownTopic = route.kind === "topic" ? route.topic : undefined;
  const shownProject = route.kind === "project" ? route.project : undefined;
  const hasShownTopic = useApp((s) => !shownTopic || !!s.state.topics[shownTopic]);
  const lastShown = useRef<string>(undefined);
  const jumpSeq = useApp((s) => s.jumped?.seq ?? 0);
  const jumpedTopic = useApp((s) => s.jumped?.topic);
  const lastJump = useRef(0);
  const scrollJump = useRef(0);
  useEffect(() => {
    const newJump = jumpSeq !== lastJump.current && (!jumpedTopic || jumpedTopic === shownTopic);
    if (newJump) {
      lastJump.current = jumpSeq;
      scrollJump.current = jumpSeq;
      if (tab !== "chats") {
        setTab("chats");
        return;
      }
    }
    if (tab !== "chats") scrollJump.current = 0;
    const isJump = scrollJump.current === jumpSeq && jumpSeq !== 0 && (!jumpedTopic || jumpedTopic === shownTopic);
    if (!hasShownTopic) return;
    if (shownTopic) {
      lastShown.current = shownTopic;
      store.reveal(shownTopic);
    } else if (shownProject) store.revealProject(shownProject);
    const chatId = shownTopic ?? (route.kind === "home" ? lastShown.current : undefined);
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        if (isJump) scrollJump.current = 0;
        const box = list.current;
        // A phone's list is hidden while a chat is open.
        if (!box || !box.getClientRects().length) return;
        const target = shownProject
          ? box.querySelector<HTMLElement>(`.project[data-project="${CSS.escape(shownProject)}"]`)
          : chatId
            ? (box.querySelector<HTMLElement>(".row.is-selected") ?? box.querySelector<HTMLElement>(`.row[data-flip="${CSS.escape(chatId)}"], .row[data-flip$="/${CSS.escape(chatId)}"]`))
            : null;
        if (!target) return;
        if (isJump) {
          const header = target.closest("section.group")?.querySelector<HTMLElement>(".project");
          if (header) {
            let nextTop = offsetIn(header, box);
            const targetBottom = offsetIn(target, box) + target.offsetHeight;
            if (targetBottom - nextTop > box.clientHeight) nextTop = targetBottom - box.clientHeight + 8;
            box.scrollTop = Math.max(0, nextTop);
          } else {
            box.scrollTop = Math.max(0, offsetIn(target, box));
          }
          return;
        }
        const outer = box.getBoundingClientRect();
        const inner = target.getBoundingClientRect();
        if (inner.top < outer.top) box.scrollTop += inner.top - outer.top - 8;
        else if (inner.bottom > outer.bottom) box.scrollTop += inner.bottom - outer.bottom + 8;
      });
    });
    return () => cancelAnimationFrame(frame);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shownTopic, shownProject, hasShownTopic, tab, route.kind, jumpSeq, jumpedTopic]);
  const online = link.kind === "online";
  useEffect(() => {
    // Project headers show task and schedule buttons when a project has any.
    if (!online) return;
    if (!store.schedules && !store.schedulesLoading) store.refreshSchedules();
    if (!store.tasks && !store.tasksLoading && personalHub) store.refreshTasks();
  }, [online, personalHub]);
  const setTab = (value: Tab) => {
    setTabState(value);
    // Agents are chosen on the chat list only.
    if (value !== "chats") store.endSelecting();
  };
  const selecting = !!selection && tab === "chats";
  // The chat list's search is the switcher's, with a keyboard: the box opens it with what was typed.
  // History, agents being chosen, and a phone's list, as on iOS, filter in place.
  const pops = tab === "chats" && !selecting && !phone;
  const listQuery = pops ? "" : query;
  const popUp = (text = "") => {
    search.current?.blur();
    store.openSearch(text);
  };
  useEffect(() => {
    if (!selecting) return;
    const key = (event: KeyboardEvent) => {
      // Escape closes an open dialog or menu first, and clears a search before that.
      if (event.key !== "Escape" || event.defaultPrevented || document.querySelector("dialog[open], .menu-layer")) return;
      store.endSelecting();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [selecting]);
  useShortcut("searchChats", () => {
    if (pops) return store.openSearch();
    revealList();
    // A narrow window draws the list as it comes back.
    requestAnimationFrame(() => {
      search.current?.focus();
      search.current?.select();
    });
  });
  // The tabs and the header's buttons: each key does what its control does, the list shown.
  const showTab = (value: Tab) => {
    revealList();
    setTab(value);
  };
  useShortcut("chats", () => showTab("chats"));
  useShortcut("history", () => showTab("history"));
  useShortcut("newAgent", () => setNewAgent({}));
  useShortcut(
    "selectAgents",
    () => {
      if (selecting) return store.endSelecting();
      revealList();
      setTab("chats");
      store.startSelecting();
    },
  );
  useShortcut("markAllRead", () => {
    if (!store.unreadChats()) return false;
    store.paletteArmed = "mark-all-read";
    store.openSearch(">mark all");
  });
  useShortcut("toggleListBy", () => {
    revealList();
    setTab("chats");
    store.toggleListBy();
  });
  useShortcut("talkToMaster", () => store.startVoiceMode(store.masterTopic), talkOn);
  useShortcut("command", () => store.enterCommand(), !!voiceOn);
  const switcherKey = useActionKey("switcher");
  const markAllKey = useActionKey("markAllRead");
  const unreadChats = useApp((s) => s.unreadChats());
  const markAll = () =>
    setConfirm({
      title: "Mark all as read?",
      message: unreadChats === 1 ? "Mark 1 chat as read." : `Mark ${unreadChats} chats as read.`,
      confirm: "Mark as read",
      onConfirm: () => void store.markAllRead(),
    });
  const listByKey = useActionKey("toggleListBy");
  const listByHint = useHint("toggleListBy");
  // Pulled down, the chat list reconnects at once and the history rereads, as on iOS.
  const pull = usePullToRefresh(() => (tab === "history" ? store.refreshHistory() : store.reconnectNow()), { scroller: list });
  const onResume = (entry: HistoryEntry) => setConfirm(resumeConfirmation(entry));
  return (
    <nav className={cx("sidebar", rowSize !== "regular" && `sidebar--rows-${rowSize}`)} aria-label="Chats">
      {phone && tab === "chats" && <h1 className="phone-title">{by === "state" ? "Inbox" : "Projects"}</h1>}
      <div className="sidebar__search">
        <span className="search">
          <Search size={15} aria-hidden />
          <input
            ref={search}
            type="search"
            value={listQuery}
            onChange={(e) => (pops ? popUp(e.target.value) : setQuery(e.target.value))}
            onFocus={() => pops && popUp()}
            onKeyDown={(e) => {
              if (pops) return;
              if (e.key === "Escape" && query) {
                // The search clears first; selecting goes on.
                e.preventDefault();
                setQuery("");
              }
              // Enter opens the top result; Down moves into the results.
              const first = query.trim() ? list.current?.querySelector<HTMLElement>("a.hit, .row__link") : null;
              if (first && (e.key === "Enter" || e.key === "ArrowDown")) {
                e.preventDefault();
                if (e.key === "Enter") first.click();
                else first.focus();
              }
            }}
            placeholder={pops ? "Search or jump" : tab !== "chats" ? "Search history" : searchPrompt(scope)}
            aria-label={tab !== "chats" ? "Search history" : "Search chats"}
          />
          {listQuery ? (
            <button type="button" className="search__clear" onClick={() => setQuery("")} aria-label="Clear search">
              <X size={14} />
            </button>
          ) : (
            switcherKey && <HintChip keys={switcherKey} className="key-hint--always" />
          )}
        </span>
        {tab === "chats" && listQuery && (
          <Segmented
            size="sm"
            label="Search in"
            value={scope}
            onChange={setScope}
            options={SCOPES}
          />
        )}
        {tab === "chats" ? (
          <span className="list-by" role="radiogroup" aria-label="Group chats" title={listByKey ? `By state / By project (${listByKey})` : undefined}>
            {(["state", "project"] as const).map((value) => (
              <button key={value} type="button" role="radio" aria-checked={by === value} className={cx("list-by__option", by === value && "is-on")} onClick={() => setBy(value)}>
                {value === "state" ? "By state" : "By project"}
              </button>
            ))}
            {listByHint && <HintChip keys={listByHint} />}
          </span>
        ) : (
          <span className="list-by">
            <button type="button" className="list-by__back" onClick={() => setTab("chats")}>
              <ArrowLeft size={13} aria-hidden /> Chats
            </button>
            <span className="list-by__title">History</span>
          </span>
        )}
        {tab === "chats" && (
          <button type="button" className="mark-all" aria-label="Mark all as read" title={markAllKey ? `Mark all as read (${markAllKey})` : "Mark all as read"} disabled={unreadChats === 0} onClick={markAll}>
            <CheckCheck size={14} aria-hidden />
          </button>
        )}
        <span className={cx("link-dot", `link-${link.kind}`)} title={link.kind === "online" ? "Connected" : link.kind === "refused" ? link.message : "Not connected"} role="img" aria-label={link.kind === "online" ? "Connected" : "Not connected"} />
      </div>
      <ConnectionBanner />
      <div className="sidebar__list" ref={list}>
        {pull.indicator}
        {tab === "history" ? (
          <HistoryList query={listQuery} onResume={onResume} onConfirm={setConfirm} />
        ) : (
          <ChatsList by={by} query={listQuery} scope={scope} onNewAgent={(project) => setNewAgent({ project })} onResume={onResume} onConfirm={setConfirm} />
        )}
      </div>
      <ScreenKeys screens={screens} />
      {!phone && <SidebarFoot screens={screens} />}
      {phone && !selecting && (
        <TabBar
          screens={screens}
          onNewAgent={() => setNewAgent({})}
          onHistory={() => setTab("history")}
          onChats={() => setTab("chats")}
          onConfirm={setConfirm}
          onSelect={() => {
            setTab("chats");
            store.startSelecting();
          }}
        />
      )}
      {selecting && <SelectionBar chosen={selection} onNewManager={(members) => setNewAgent({ members, manager: true })} onAddTo={setAddingTo} onConfirm={setConfirm} />}
      {/* A manager of chosen chats keeps its dialog, with its team; every other new chat is the new chat screen. */}
      {newAgent &&
        (newAgent.members?.length || newAgent.manager ? (
          <NewAgentDialog project={newAgent.project} members={newAgent.members} manager={newAgent.manager} onClose={() => setNewAgent(null)} />
        ) : (
          <NewChat project={newAgent.project} onClose={() => setNewAgent(null)} />
        ))}
      {addingTo && <AddToManagerDialog members={addingTo} onClose={() => setAddingTo(null)} />}
      {pins && <PinsDialog onClose={() => store.editPins(false)} />}
      {confirm && <ConfirmDialog confirmation={confirm} onClose={() => setConfirm(undefined)} />}
    </nav>
  );
}

export { Trash2 };

/** The chosen chats, deleted once confirmed in one dialog; choosing ends then. */
function deleteChosen(ids: string[]): Confirmation {
  const asked = deleteConfirmation(ids.map(chatTarget));
  return {
    ...asked,
    onConfirm: (value) => {
      store.endSelecting();
      return asked.onConfirm(value);
    },
  };
}
