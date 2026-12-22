// The palette (Ctrl+K): one box for jumping and doing. Empty, it lists what needs the owner, then
// recent chats, then a few actions; typing searches chats, projects and messages; ">" lists the
// actions only. Ctrl+1…9 opens the numbered chats.
import { CheckCheck, Home, Keyboard, MessageSquareText, Pin, Play, Plus, Search, Settings, SquareCheck, AudioLines, Headset, History, ListTree, Layers } from "lucide-react";
import { Fragment, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import * as chat from "../kit/chatState";
import type { SearchHit } from "../kit/chatState";
import { type BindingId, MAC, label as keyLabel } from "../kit/keymap";
import { snoozeChoices } from "../kit/lists";
import { lifecycleIcons, runLifecycle } from "./lifecycle";
import { sectionOf, useSections } from "./sections";
import { needsAttention, topicPlace, type Topic } from "../kit/models";
import { type MessageResults, type SearchScope, INITIAL_SCOPE, NO_MESSAGES, SCOPES, findsMessages, findsTitles, searchMessages, searchPrompt, searchable } from "../kit/search";
import { groupTitle } from "../kit/sharing";
import { type HistoryEntry, historyMatches, shownEntry, unmutedFirst } from "../kit/support";
import { type SwitcherEntry, chatVisit, projectVisit, rankSwitcher } from "../kit/switcher";
import { ago } from "../kit/words";
import { relative } from "../kit/time";
import { store, useApp, voiceModeOn } from "../model/store";
import { resumeConfirmation } from "./chatActions";
import { Dialog, type Confirmation, ChatPicture, Empty, PlaceLine, entryPlace, Segmented, StateGlyph, TopicGlyph, cx } from "./common";
import { AgentPick, ProjectSquare } from "./picks";
import { useRowWords } from "./rowWords";
import { useScreens } from "./screens";
import { Caps, currentKeys, focusComposerSoon, runAction } from "./shortcuts";
import { highlight } from "./TopicRow";

/** A chat or a project the palette lists. */
type Choice = ({ kind: "chat"; topic: Topic } | { kind: "project"; agents: number }) & { key: string; title: string; project?: string; activity: number; exited: boolean };

/** Something to do: it closes the palette, then runs. */
interface PaletteAction {
  key: string;
  label: string;
  /** What it does, before a name that doesn't say. */
  verb?: string;
  icon: ReactNode;
  /** Its keys, as the keyboard names them. */
  keys?: string;
  /** A screen's figure beside its name: a plugin's status, or a count. */
  detail?: { text: string; tone?: string };
  /** Asks first: the row turns into this question, kept a moment, and a second choice runs it. */
  confirm?: string;
  run: () => void;
}

type Section = "Needs you" | "Recent" | "Actions" | "Messages" | "Ended";

/** What the palette offers: a chat or project by name, a message found, an ended conversation to resume, or an action. */
type Option = { section?: Section } & (
  | { kind: "choice"; key: string; choice: Choice }
  | { kind: "hit"; key: string; hit: SearchHit }
  | { kind: "resume"; key: string; entry: HistoryEntry }
  | { kind: "action"; key: string; action: PaletteAction }
);

/** How many recent chats and actions the empty palette shows after what needs the owner. */
const RECENT = 6;
const FEATURED = 4;

/** Every action the old icon strip and screen list reached, and the rest of what the app does on a key. */
function useActions(): PaletteAction[] {
  const screens = useScreens();
  const talk = useApp(voiceModeOn);
  const voice = useApp((s) => !!s.state.transcription);
  const unread = useApp((s) => s.unreadChats());
  const by = useApp((s) => s.listBy);
  // The chat in view, which Snooze and Settle act on: not the Master, which stays in the list.
  const here = useApp((s) => (s.route.kind === "topic" && s.route.topic ? s.state.topics[s.route.topic] : undefined));
  const choices = useMemo(() => snoozeChoices(Date.now(), -new Date().getTimezoneOffset()), [here?.id]);
  const lifecycle: PaletteAction[] =
    here && !here.master && here.state !== "exited"
      ? here.snoozedUntilMs && here.snoozedUntilMs > Date.now()
        ? [{ key: "unsnooze", label: "Unsnooze", icon: lifecycleIcons.unsnooze, run: () => runLifecycle("unsnooze", here.id) }]
        : choices
            .filter((choice) => choice.untilMs !== null)
            .map((choice) => ({ key: `snooze:${choice.id}`, label: `Snooze ${choice.title.toLowerCase()}`, icon: lifecycleIcons.snooze, run: () => void store.snoozeAgent(here.id, choice.untilMs as number) }))
      : [];
  const settling: PaletteAction[] =
    here && !here.master ? [here.settled ? { key: "unsettle", label: "Unsettle", icon: lifecycleIcons.unsettle, run: () => runLifecycle("unsettle", here.id) } : { key: "settle", label: "Settle", icon: lifecycleIcons.settle, run: () => runLifecycle("settle", here.id) }] : [];
  const keyOf = (id: BindingId) => {
    const first = currentKeys().get(id)?.[0];
    return first ? keyLabel(first, MAC) : undefined;
  };
  const act = (id: BindingId) => () => void runAction(id);
  const at = (id: BindingId, key: string, label: string, icon: ReactNode, run?: () => void, confirm?: string): PaletteAction => ({ key, label, icon, keys: keyOf(id), run: run ?? act(id), confirm });
  const opens = (action: PaletteAction, verb = "Open"): PaletteAction => ({ ...action, verb });
  return [
    at("newAgent", "new-agent", "New agent", <Plus size={15} />),
    ...(unread > 0 ? [at("markAllRead", "mark-all-read", "Mark all as read", <CheckCheck size={15} />, () => void store.markAllRead(), unread === 1 ? "Mark 1 chat as read" : `Mark ${unread} chats as read`)] : []),
    at("selectAgents", "select", "Select agents", <SquareCheck size={15} />),
    ...(talk ? [at("talkToMaster", "talk", "Talk to Master", <AudioLines size={15} />, () => store.startVoiceMode(store.masterTopic))] : []),
    ...(voice ? [opens(at("command", "command", "Command mode", <Headset size={15} />, () => store.enterCommand()), "Start")] : []),
    at("master", "master", "Open the Master", <MessageSquareText size={15} />),
    opens(at("history", "history", "History", <History size={15} />)),
    { key: "home", label: "Home", verb: "Open", icon: <Home size={15} />, run: () => store.showOverview() },
    ...screens.map((screen) => ({
      ...opens(at(screen.id, `screen:${screen.id}`, screen.label, screen.icon(15), screen.run)),
      detail: screen.status ? { text: screen.status.text, tone: screen.status.tone } : screen.count ? { text: String(screen.count) } : undefined,
    })),
    by === "state" ? at("toggleListBy", "by-project", "Group by project", <ListTree size={15} />, () => store.setListBy("project")) : at("toggleListBy", "by-state", "Group by state", <Layers size={15} />, () => store.setListBy("state")),
    { key: "pins", label: "Edit pins", icon: <Pin size={15} />, run: () => store.editPins(true) },
    opens(at("settings", "settings", "Settings", <Settings size={15} />, () => store.show({ kind: "settings" }))),
    opens(at("cheatSheet", "keys", "Keyboard shortcuts", <Keyboard size={15} />, () => store.openKeyboard("cheatSheet")), "Show"),
    ...lifecycle,
    ...settling,
  ];
}

/** The numbered chat options: Ctrl+1…9 open the first nine. */
const NUMBERED = 9;

/** How long a question in the palette waits for its second choice. */
const ARMED_MS = 4000;

/** What a chat waits for, as its row in the list says it. */
function Asks({ topic }: { topic: Topic }) {
  const { ask } = useRowWords(topic);
  return ask ? <span className="item__sub is-said">{ask}</span> : null;
}

export function Palette({ onClose, onConfirm }: { onClose: () => void; onConfirm: (c: Confirmation) => void }) {
  const state = useApp((s) => s.state);
  const starting = useApp((s) => s.resuming);
  const history = useApp((s) => s.history);
  const visits = useApp((s) => s.visits);
  const route = useApp((s) => s.route);
  const online = useApp((s) => s.isOnline);
  const historyError = useApp((s) => s.historyError);
  const actions = useActions();
  const [query, setQueryText] = useState(() => {
    const typed = store.switcherQuery;
    store.switcherQuery = "";
    return typed;
  });
  // Each search starts on titles; clearing it forgets a picked scope.
  const [scope, setScope] = useState<SearchScope>(INITIAL_SCOPE);
  const setQuery = (value: string) => {
    setQueryText(value);
    if (!value) setScope(INITIAL_SCOPE);
  };
  const [active, setActive] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  // After the dialog opened, which puts the focus on its first button; the caret after the text carried over.
  useEffect(() => {
    const field = input.current;
    if (!field) return;
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
  }, []);
  useEffect(() => {
    // Which provider each chat runs comes from the history, as do ended conversations.
    if (!store.history && !store.historyLoading) void store.refreshHistory();
  }, []);
  const sections = useSections();
  const doing = query.startsWith(">");
  const empty = !query.trim();
  const typed = doing ? query.slice(1).trim().toLowerCase() : query;
  const all = useMemo(() => {
    void starting;
    const view = store.view;
    const tree = chat.tree(view, "", true);
    const seen = new Set<string>();
    const out: Choice[] = [];
    for (const topic of [...(tree.master ? [tree.master] : []), ...tree.sections.flatMap((s) => s.rows.map((r) => r.topic))]) {
      if (seen.has(topic.id)) continue;
      seen.add(topic.id);
      const group = topic.group ? state.groups[topic.group] : undefined;
      out.push({ kind: "chat", key: `chat:${topic.id}`, topic, title: chat.displayName(state, topic.id), project: group ? groupTitle(group) : undefined, activity: chat.activity(state, topic), exited: topic.state === "exited" });
    }
    const projects = new Set<string>();
    for (const section of tree.sections) {
      if (projects.has(section.title)) continue;
      projects.add(section.title);
      const ids = new Set(section.topics.map((t) => t.id));
      const activity = Math.max(0, ...section.topics.map((t) => chat.activity(state, t)));
      out.push({ kind: "project", key: `project:${section.id}`, title: section.title, agents: ids.size, activity, exited: false });
    }
    return out;
  }, [state, starting]);
  const searching = searchable(query) && !doing;
  const titles = !searching || findsTitles(scope);
  const ranked = useMemo(() => {
    if (!titles || doing) return [];
    const shownTopic = route.kind === "topic" ? route.topic : undefined;
    const shownProject = route.kind === "project" ? route.project : undefined;
    const entries: SwitcherEntry[] = all.map((c) => {
      const visit = c.kind === "chat" ? chatVisit(c.topic.id) : projectVisit(c.title);
      const current = c.kind === "chat" ? !!shownTopic && c.topic.id === shownTopic : c.title === shownProject;
      const muted = c.kind === "chat" && !!c.topic.muted;
      // A chat is found by where it runs too (#381).
      const place = c.kind === "chat" ? topicPlace(c.topic)?.full : undefined;
      return { title: c.title, project: c.project, place, activity: c.activity, exited: c.exited, muted, isProject: c.kind === "project", visited: visits[visit], current };
    });
    return rankSwitcher(entries, empty ? "" : query, 60).map((i) => all[i]);
  }, [all, query, visits, route, titles, doing, empty]);
  // Messages wait for a pause in typing, and a newer query cancels them.
  const [found, setFound] = useState<MessageResults>(NO_MESSAGES);
  useEffect(() => searchMessages(() => store.view, doing ? "" : query, scope, setFound), [query, scope, doing]);
  const scanning = searching && findsMessages(scope);
  const hits = scanning ? found.hits : [];
  // Ended conversations without a chat, ready to resume; one whose chat is listed is found as its chat.
  const exited = useMemo(
    () =>
      searching && titles
        ? unmutedFirst((history ?? []).filter((e) => e.exited && historyMatches(e, query) && !(e.topic && state.topics[e.topic])))
            .slice(0, 20)
            .map((e) => shownEntry(e, starting, state.topics))
        : [],
    [searching, titles, history, query, state, starting],
  );
  const loadingHistory = searching && titles && !history && !historyError && online;
  const options: Option[] = useMemo(() => {
    const choice = (c: Choice, section?: Section): Option => ({ kind: "choice", key: c.key, choice: c, section });
    const action = (a: PaletteAction, section?: Section): Option => ({ kind: "action", key: `action:${a.key}`, action: a, section });
    if (doing) return actions.filter((a) => !typed || a.label.toLowerCase().includes(typed)).map((a) => action(a));
    if (empty) {
      // What waits longest first, then where the owner was; the rest of the actions are a `>` away.
      const asking = new Map((sectionOf(sections, "needs_you")?.rows ?? []).map((r, i) => [r.topic, i]));
      const needs = all
        .filter((c): c is Choice & { kind: "chat" } => c.kind === "chat" && !c.topic.master && asking.has(c.topic.id) && needsAttention(c.topic.state))
        .sort((a, b) => (asking.get(a.topic.id) ?? 0) - (asking.get(b.topic.id) ?? 0));
      const taken = new Set(needs.map((c) => c.key));
      const recent = ranked.filter((c) => c.kind === "chat" && !taken.has(c.key)).slice(0, RECENT);
      return [...needs.map((c, i) => choice(c, i === 0 ? "Needs you" : undefined)), ...recent.map((c, i) => choice(c, i === 0 ? "Recent" : undefined)), ...actions.slice(0, FEATURED).map((a, i) => action(a, i === 0 ? "Actions" : undefined))];
    }
    return [
      ...ranked.map((c) => choice(c)),
      ...hits.map((hit, i): Option => ({ kind: "hit", key: `hit:${hit.topic ?? ""}:${hit.message.id}`, hit, section: i === 0 ? "Messages" : undefined })),
      ...exited.map((entry, i): Option => ({ kind: "resume", key: `resume:${entry.id}`, entry, section: i === 0 ? "Ended" : undefined })),
    ];
  }, [doing, empty, sections, typed, actions, all, ranked, hits, exited]);
  // The first nine chats listed, numbered for Ctrl+1…9.
  const numbered = useMemo(() => {
    const out = new Map<number, number>();
    options.forEach((o, i) => {
      if (o.kind === "choice" && o.choice.kind === "chat" && out.size < NUMBERED) out.set(i, out.size + 1);
    });
    return out;
  }, [options]);
  useEffect(() => setActive(0), [query, scope]);
  useEffect(() => {
    list.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [active]);
  // An action that asks waits for a second choice, a few seconds at most.
  const [armed, setArmed] = useState<string | undefined>(() => {
    const key = store.paletteArmed;
    store.paletteArmed = undefined;
    return key;
  });
  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(undefined), ARMED_MS);
    return () => clearTimeout(timer);
  }, [armed]);
  const open = (pick: Option) => {
    if (pick.kind === "action" && pick.action.confirm && armed !== pick.action.key) return setArmed(pick.action.key);
    onClose();
    if (pick.kind === "action") {
      // After the palette has gone: what the action opens takes the focus.
      requestAnimationFrame(() => pick.action.run());
      return;
    }
    if (pick.kind === "resume") return onConfirm(resumeConfirmation(pick.entry));
    if (pick.kind === "hit") {
      if (pick.hit.topic) store.openFromSwitcher(pick.hit.topic);
      else store.show({ kind: "topic", topic: pick.hit.topic });
      return focusComposerSoon(true);
    }
    const choice = pick.choice;
    if (choice.kind === "project") return store.show({ kind: "project", project: choice.title });
    store.openFromSwitcher(choice.topic.id);
    focusComposerSoon(true);
  };
  const optionId = (i: number) => `switcher-option-${i}`;
  const busy = (scanning && found.query !== query) || loadingHistory;
  return (
    <Dialog title="Search" onClose={onClose} className="switcher">
      <span className="switcher__field">
        <Search size={16} aria-hidden />
        <input
          ref={input}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={doing ? "Actions" : !query ? "Jump to a chat, or > for actions" : searchPrompt(scope)}
          aria-label={doing ? "Action" : scope === "messages" ? "Search messages" : "Chat, project, or message"}
          role="combobox"
          aria-expanded
          aria-controls="switcher-list"
          aria-activedescendant={options.length ? optionId(active) : undefined}
          spellCheck={false}
          onKeyDown={(e) => {
            const count = options.length;
            if ((e.ctrlKey || e.metaKey) && /^[0-9]$/.test(e.key)) {
              // Ctrl+1…9 the numbered chats; Ctrl+0 the Master.
              e.preventDefault();
              const n = Number(e.key);
              const at = n === 0 ? options.findIndex((o) => o.kind === "choice" && o.choice.kind === "chat" && o.choice.topic.master) : [...numbered].find(([, number]) => number === n)?.[0] ?? -1;
              const pick = options[at];
              if (pick) open(pick);
              else if (n === 0 && store.masterTopic) {
                onClose();
                store.openFromSwitcher(store.masterTopic);
              }
            } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              if (count) setActive((active + (e.key === "ArrowDown" ? 1 : count - 1)) % count);
            } else if (e.key === "PageDown" || e.key === "PageUp") {
              e.preventDefault();
              if (count) setActive(Math.max(0, Math.min(count - 1, active + (e.key === "PageDown" ? 8 : -8))));
            } else if (e.key === "Enter" && !e.nativeEvent.isComposing) {
              e.preventDefault();
              const pick = options[active];
              if (pick) open(pick);
            }
          }}
        />
      </span>
      {searching && (
        <Segmented
          size="sm"
          label="Search in"
          value={scope}
          onChange={(value) => {
            setScope(value);
            // The arrows and Enter go on choosing from the field.
            input.current?.focus();
          }}
          options={SCOPES}
        />
      )}
      <div className="switcher__list" role="listbox" id="switcher-list" aria-label="Chats, projects, and messages" aria-busy={busy} ref={list}>
        {!options.length && !busy && <Empty title={doing ? "No such action." : all.length || query ? "Nothing matches." : "No chats yet."}>{doing ? "Try part of its name." : searching && scope === "titles" ? "Search All to look in messages too." : query ? "Try fewer letters, or > for actions." : undefined}</Empty>}
        {options.map((o, i) => {
          const number = numbered.get(i);
          const common = {
            id: optionId(i),
            "data-index": i,
            role: "option",
            "aria-selected": i === active,
            onMouseMove: () => i !== active && setActive(i),
            onClick: () => open(o),
          } as const;
          const keys = o.kind === "action" ? o.action.keys : number ? `${MAC ? "⌘" : "Ctrl"} ${number}` : undefined;
          const row = (() => {
            const end = keys && <Caps keys={keys} className="switcher__keys" />;
            const row = (kind?: string) => ({ ...common, className: cx("item switcher__option", kind, i === active && "is-active") });
            if (o.kind === "action") {
              const { action } = o;
              const asks = action.confirm && armed === action.key;
              return (
                <div key={o.key} {...row("is-action")}>
                  <span className="item__lead">{action.icon}</span>
                  <span className="item__body">
                    <span className="item__line">
                      <span className="switcher__action">
                        {action.verb && !asks && <span aria-hidden>{action.verb} </span>}
                        <span className="switcher__title">{asks ? action.confirm : action.label}</span>
                      </span>
                      {action.detail && <span className={cx("item__end", action.detail.tone && `is-${action.detail.tone}`)}>{action.detail.text}</span>}
                    </span>
                  </span>
                  {end}
                </div>
              );
            }
            if (o.kind === "hit") {
              const hit = o.hit;
              const topic = hit.topic ? state.topics[hit.topic] : undefined;
              const manager = topic && !topic.master ? store.managerNameOf(topic.id) : undefined;
              return (
                <div key={o.key} {...row("is-hit")}>
                  <span className="item__lead">{topic ? <TopicGlyph topic={topic} /> : <MessageSquareText size={15} aria-hidden />}</span>
                  <span className="item__body">
                    <span className="item__line item__line--agent">
                      <ChatPicture avatar={topic?.avatar} />
                      <span className="item__title switcher__title">{topic?.master ? "Master" : chat.displayName(state, hit.topic)}</span>
                      <span className="item__end num">{[manager && `under ${manager}`, relative(hit.message.ts)].filter(Boolean).join(" · ")}</span>
                    </span>
                    <span className="item__sub">{highlight(hit.snippet, found.query)}</span>
                  </span>
                </div>
              );
            }
            if (o.kind === "resume") {
              const entry = o.entry;
              return (
                <div key={o.key} {...row("is-resume")}>
                  <span className="item__lead">
                    <StateGlyph state="exited" size={16} />
                  </span>
                  <span className="item__body">
                    <span className="item__line">
                      <span className="item__title switcher__title">{entry.title}</span>
                      <span className="item__end switcher__resume">
                        <Play size={12} aria-hidden /> Resume
                      </span>
                    </span>
                    <PlaceLine parts={entryPlace(entry)} provider={entry.provider} className="item__sub" />
                  </span>
                </div>
              );
            }
            const c = o.choice;
            if (c.kind === "project") {
              return (
                <div key={o.key} {...row("is-project")}>
                  <span className="item__lead">
                    <ProjectSquare project={c.title} />
                  </span>
                  <span className="item__body">
                    <span className="item__line">
                      <span className="item__title switcher__title">{c.title}</span>
                    </span>
                    <span className="item__sub">Project · {c.agents === 1 ? "1 agent" : `${c.agents} agents`}</span>
                  </span>
                </div>
              );
            }
            return (
              <div key={o.key} {...row()}>
                <AgentPick topic={c.topic} title={c.title} className="switcher__title" says={empty && <Asks topic={c.topic} />} end={c.activity > 0 ? ago(c.activity) : undefined} />
                {end}
              </div>
            );
          })();
          return o.section ? (
            <Fragment key={o.key}>
              <div className="switcher__label" role="presentation">
                {o.section}
              </div>
              {row}
            </Fragment>
          ) : (
            row
          );
        })}
        {busy && !options.length && <p className="switcher__none">Searching…</p>}
      </div>
    </Dialog>
  );
}
