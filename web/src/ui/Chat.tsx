// One conversation: its messages, the bars beneath them, and the composer.
import { above, isManager } from "../kit/teams";
import { type RowFacts, rowLook, teamWords } from "../kit/rowLook";
import { MailOpen, Pin as PinIcon, PinOff, UsersRound, ArrowDown, ArrowUpRight, AudioLines, Bell, BellMinus, BellOff, BellRing, Bookmark, BookmarkOff, Flame, Infinity as Lasting, ChevronDown, Gauge, Hand, ImageIcon, Images, MoreHorizontal, PanelRightClose, PanelRightOpen, Pencil, Play, RefreshCw, RotateCw, Search, Server, Share, Square, SlidersHorizontal, SquareTerminal, StopCircle, Trash2, UserPlus, Users, X } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import * as chat from "../kit/chatState";
import { displayName, unread } from "../kit/chatState";
import { type Message, type Pin, sandboxDown, rowMessages, startable, stateLabel, topicPlace, unreachableWorker } from "../kit/models";
import { isResolvedMenu, showsButtons } from "../kit/question";
import type * as Wire from "../kit/wire";
import { groupPlaces } from "../kit/approval";
import { canShare, shareText } from "./share";
import { type ChatMode, store, useApp, voiceModeOn, type Outgoing } from "../model/store";
import { ApprovalBanner, ConnectionBanner, FindBar, ListenBar, QueueBar, QueuedCards, WorkingBar } from "./Bars";
import { belowButton } from "../kit/press";
import { useShortcut } from "./shortcuts";
import { Button, ChatMark, Chip, Segmented, GlyphCounts, LimitedWords, type Confirmation, ConfirmDialog, type MenuItem, DeclaredMark, DeletesIn, Dialog, Empty, MutedMark, Menu, RowHost, RELOAD_WORDS, Spinner, StaleFor, UnreadBadge, TeamTags, cx, separator, useMenu } from "./common";
import { Composer, ComposerModes, prepareFiles } from "./Composer";
import { Markdown, StyledText } from "./Markdown";
import { ChatPictureDialog } from "./ChatPicture";
import { ChatPhotos } from "./Media";
import { chatMedia } from "../model/viewer";
import { MessageRow, RoutineRunRow } from "./MessageRow";
import { GROWING_TEXT, OPENING_TEXT, filling } from "./opening";
import { PageViewer } from "./Pages";
import { PinnedStrip } from "./Pins";
import { SubagentStrip } from "./Subagents";
import { chatTarget, deleteConfirmation, renameConfirmation, restartAgent, stopConfirmation, stopItem, useStopControl, useUpdateLabel } from "./chatActions";
import { type ChatAction, type ChatMenuItem, chatMenu } from "../kit/chatMenu";
import { NewChat } from "./NewChat";
import { TeamChoicesDialog } from "./TeamChoices";
import { SnoozeDialog, lifecycleIcons, runLifecycle, snoozeItem } from "./lifecycle";
import { UsageDialog } from "./Usage";
import { useAgentFacts } from "./agentFacts";
import { providerName } from "../kit/usage";
import { StartCard, StartStatus, useStartView } from "./Start";
import { VoicePanel, VoicePill } from "./Voice";
import { type ChatAction as ShareAction, allows, inputBlocked, sharedWith } from "../kit/sharing";
import { SharedInputLine, SharedMark } from "./Sharing";
import { usePullUpToRefresh } from "./touch";
import { useChatMenuItems } from "./plugin/slots";
import { usePhone } from "./viewport";

const PAGE = 60;

let dayFormat: Intl.DateTimeFormat | undefined;
function dayLabel(ts: number): string {
  dayFormat ??= new Intl.DateTimeFormat(undefined, { weekday: "long", day: "numeric", month: "long" });
  return dayFormat.format(new Date(ts));
}

/** A whole message, selectable, for text too long for its bubble. */
export function Reader({ message, onClose }: { message: Message; onClose: () => void }) {
  return (
    <Dialog
      title={message.format === "progress" ? "Activity" : "Message"}
      onClose={onClose}
      wide
      actions={
        canShare() && message.text ? (
          <button type="button" className="icon-button" onClick={() => shareText(message.text)} aria-label="Share" title="Share">
            <Share size={16} />
          </button>
        ) : undefined
      }
    >
      <div className="reader">
        {message.format === "markdown" || message.format === "progress" ? (
          <Markdown text={message.text} dimQuotes={message.format === "progress"} />
        ) : message.format === "styled" ? (
          <p className="plain">
            <StyledText text={message.text} bold={message.bold} />
          </p>
        ) : (
          <p className="plain">{message.text}</p>
        )}
      </div>
    </Dialog>
  );
}

/** A chat whose history could not be read: says so with Retry, or that it is read again; `above` its messages, in place of the empty chat without. */
function HistoryUnread({ topic, state, above }: { topic: string; state: Wire.TopicHistory; above: boolean }) {
  return (
    <div className={cx("chat__history", above && "is-above")} data-testid="chat-history">
      {state === "retrying" ? (
        <Empty icon={<Spinner size={22} label="Loading history" />} title="Loading history" />
      ) : (
        <Empty
          title="Couldn't load this chat's history"
          action={
            <Button size="sm" icon={<RefreshCw size={14} />} onClick={() => store.retryHistory(topic)}>
              Retry
            </Button>
          }
        />
      )}
    </div>
  );
}

/**
 * `command`: an agent's chat beside the command screen, with a way to close.
 * `beside`: a chat beside a page, with Open chat and, with `onClose`, a way to hide it.
 */
export function Chat({ topic, inspector, inspectorRoom = inspector, command, beside }: { topic?: string; inspector: boolean; inspectorRoom?: boolean; command?: "column"; beside?: { onClose?: () => void } }) {
  const state = useApp((s) => s.view);
  const info = topic ? state.topics[topic] : undefined;
  // Its start until the agent is ready; a chat Create replied with that has not arrived yet starts as one.
  const startView = useStartView(info?.start);
  const awaited = useApp((s) => !!topic && !info && s.opening.has(topic));
  const opened = useMemo((): Wire.Start => ({ phase: "launching", since_ms: Date.now() }), [topic, awaited]);
  const opening = useStartView(awaited ? opened : undefined);
  const all = useApp((s) => s.state.messages[topic ?? ""]);
  const synced = useApp((s) => !!s.state.epoch);
  // After a switch of endpoints, the open chat waits for the new one to name it.
  const carrying = useApp((s) => s.carrying(topic));
  const awaitingHistory = useApp((s) => !!topic && s.awaitingHistory.has(topic));
  const starting = useApp((s) => {
    const declared = topic ? s.state.topics[topic]?.declared : undefined;
    return !!declared && s.fileBusy.has(`${declared.folder} agent:${declared.id}`);
  });
  // What is on its way, as the kit marks it in a header; a Stop the agent outlived reads as stopping too, until it exits.
  const busyFacts = useApp((s) => {
    const info = topic ? s.state.topics[topic] : undefined;
    if (!topic || !info) return "";
    const busy = {
      deleting: s.deleting.has(topic),
      stopping: s.stopping.has(topic) || info.stoppingMs !== undefined,
      force_stopping: s.forceStopping.has(topic),
      restarting: s.restarting.has(topic),
      interrupting: s.interrupting.has(topic),
      renaming: s.renaming.has(topic),
      muting: s.muting.has(topic),
      keeping: s.keeping.has(topic),
      team_updating: s.teamUpdating.has(topic),
    };
    return JSON.stringify({ state: "idle", header: true, muted: !!info.muted, kept: !!info.kept, busy });
  });
  const busyMark = busyFacts ? rowLook(JSON.parse(busyFacts) as RowFacts).mark : null;
  const busy = busyMark?.kind === "busy" ? busyMark.label : undefined;
  const teamUpdatingThis = useApp((s) => !!topic && s.teamUpdating.has(topic));
  const mutingThis = useApp((s) => !!topic && s.muting.has(topic));
  const keepingThis = useApp((s) => !!topic && s.keeping.has(topic));
  const ephemeraling = useApp((s) => !!topic && s.ephemeraling.has(topic));
  const interrupting = useApp((s) => !!topic && s.interrupting.has(topic));
  const stopRequested = useApp((s) => !!topic && s.stopping.has(topic));
  const forcing = useApp((s) => !!topic && s.forceStopping.has(topic));
  const stopControl = useStopControl(info?.stoppingMs);
  const restarting = useApp((s) => !!topic && s.restarting.has(topic));
  const updateLabel = useUpdateLabel(info);
  const name = useApp((s) => (info?.master ? "Master" : displayName(s.state, topic)));
  const project = useApp((s) => (info?.group ? s.state.groups[info.group]?.name : undefined));
  // Another person's chat: only what the role allows; one's own in a sandbox project can be shared.
  const shared = info?.shared;
  const can = (action: ShareAction) => allows(shared, action);
  const blocked = inputBlocked(shared);
  // Another worker's while the app is on a worker, or one the coordinator does not hear: read-only until it can be reached.
  const away = useApp((s) => unreachableWorker(info, s.endpoints));
  // Where it runs (#381), in full: out of reach, its worker says so instead.
  const place = info && !away ? topicPlace(info) : undefined;
  const direct = useApp((s) => !!s.direct);
  const pairedWorker = useApp((s) => s.pairedWorker);
  const awayNote = useApp((s) => (away ? (s.endpoints?.unreachableNote(away.name) ?? "") : ""));
  const historyProvider = useApp((s) => (topic && !info?.provider ? s.history?.find((e) => e.topic === topic)?.provider : undefined));
  const provider = info?.provider ?? historyProvider;
  const stoppedEntry = useApp((s) => (topic && shared && info?.sandbox?.state === "stopped" ? s.history?.find((e) => e.topic === topic && e.exited) : undefined));
  const unreadCount = useApp((s) => unread(s.state, topic));
  // Its queued messages show as cards above the composer; the working line counts them only when none show.
  const queuedItems = useApp((s) => !!topic && (s.state.queues[topic]?.items.length ?? 0) > 0);
  const hasQueue = useApp((s) => !!topic && (!!s.state.queues[topic] || !!s.state.droppedQueues[topic]));
  const voiceTopic = useApp((s) => (s.voiceMode ? s.voiceMode.topic ?? "" : s.voiceCall ? s.voiceCallTopic ?? "" : null));
  const speakingHere = useApp((s) => !!s.speaker.current && s.speaker.current.topic === topic);
  // Its team's members by state, counted and read aloud by the kit as the team strip reads them.
  const team = useMemo(() => {
    if (!topic || !info || !isManager(info)) return undefined;
    const words = teamWords(
      Object.values(state.topics)
        .filter((t) => t.id !== topic && above(state, t.id).includes(topic))
        .map((t) => t.state),
      true,
    );
    return { counts: words.counts.map(([state, count]) => ({ state, count })), label: words.spoken };
  }, [topic, info, state]);
  const showThinking = useApp((s) => s.thinkingShown);
  const showToolCalls = useApp((s) => s.toolCallsShown);
  const showLiveDiffs = useApp((s) => s.liveDiffsShown);
  const progress = useApp((s) => (topic ? s.state.progress[topic] : undefined));
  const progressReply = useApp((s) => (topic && s.progressReply?.topic === topic ? s.progressReply : undefined));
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
  const voiceOn = useApp(voiceModeOn);
  const chatMode = useApp((s) => s.chatMode);
  const facts = useAgentFacts(topic, info?.state === "running");
  /** Harness and model, as the header's meta line names them. */
  const harnessModel = [provider ? providerName(provider) : undefined, facts?.model?.name || facts?.model?.id].filter(Boolean).join(" · ");
  const [replyTo, setReplyToMessage] = useState<Message>();
  // One reference at a time: a replied-to message clears a Progress item, and the other way round.
  const setReplyTo = useCallback((m?: Message) => {
    setReplyToMessage(m);
    if (m) store.replyToProgressItem(undefined);
  }, []);
  useEffect(() => {
    if (progressReply) setReplyToMessage(undefined);
  }, [progressReply]);
  const [shown, setShown] = useState(() => filling(all ?? [], 0, OPENING_TEXT));
  const [reading, setReading] = useState<Message>();
  const [photos, setPhotos] = useState(false);
  const [picture, setPicture] = useState(false);
  const [usage, setUsage] = useState(false);
  const [teamChoices, setTeamChoices] = useState(false);
  /** A new agent in this manager's team, its screen open. */
  const [addingToTeam, setAddingToTeam] = useState(false);
  const [finding, setFinding] = useState<string | null>(null);
  const [match, setMatch] = useState(0);
  const [confirm, setConfirm] = useState<Confirmation>();
  const deletingThis = useApp((s) => !!topic && s.deleting.has(topic));
  const [pending, setPending] = useState<Outgoing[]>([]);
  const [dropping, setDropping] = useState(false);
  const [atBottom, setAtBottom] = useState(true);
  const [pinned, setPinned] = useState<Pin>();
  const pinsRef = useRef<HTMLDivElement>(null);
  const column = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  // Pulled up past the newest message, or Refresh in the menu: the chat rereads, as on iOS.
  const refreshPull = usePullUpToRefresh(() => store.refreshAll(), scroller);
  const bottom = useRef(true);
  // Until then, a size change is a row the reader opened or closed.
  const held = useRef(0);
  const menu = useMenu();
  // Alt+.: this chat's actions, under its More button, ↑↓ and Enter to pick.
  useShortcut(
    "chatActions",
    () => {
      if (menu.open) return menu.close();
      const more = document.querySelector<HTMLElement>(".chat__head button[aria-label='More']");
      if (!more) return false;
      menu.openAt(belowButton(more.getBoundingClientRect()));
    },
    !!topic,
  );
  /** What a reference asked this chat to show, and the reply it showed, highlighted a moment. */
  const focus = useApp((s) => (topic && s.focus?.topic === topic ? s.focus : undefined));
  const focused = useRef(0);
  const [target, setTarget] = useState<string>();
  const [flash, setFlash] = useState<string>();

  const list = all ?? [];
  // The window holds `shown` rows as drawn, never raw messages: hidden thinking
  // never pushes the rest behind Show earlier.
  const running = info?.state === "running";
  // Each response on its own, albums, a resolved question's pages and typed replies
  // as one, folded runs, and the running turn's status, which lives in a bar above
  // the composer, not in the list: as the kit works them out, again only as they change.
  // Days follow the reader's calendar: a new zone works them out again.
  const zone = chat.readerZone();
  const drawn = useMemo(
    () => chat.rows(store.state, topic, { rows: shown, showThinking, showToolCalls, showLiveDiffs, running, mode: chatMode }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [list, topic, shown, showThinking, showToolCalls, showLiveDiffs, running, zone, chatMode],
  );
  // Which routine runs are open, by run id: local to this view.
  const [routineOpen, setRoutineOpen] = useState<ReadonlySet<string>>(new Set());
  const routineOpenRef = useRef(routineOpen);
  routineOpenRef.current = routineOpen;
  const { start, rows } = drawn;
  const messages = drawn.shown;
  /** How the window counts rows, for a jump to an older reply. */
  const counting = useRef({ showThinking, showToolCalls, showLiveDiffs, mode: chatMode });
  counting.current = { showThinking, showToolCalls, showLiveDiffs, mode: chatMode };
  // When this device first saw the turn run, for the working line's elapsed time.
  const [seen, setSeen] = useState(() => Date.now());
  useEffect(() => {
    if (running) setSeen(Date.now());
  }, [running, topic]);
  // The kit works it out over all the chat's messages, not only the window's, as they change.
  const started = info?.turnStartedMs;
  const since = useMemo(
    () => (running ? chat.turnStart(store.state, topic, seen, started) : undefined),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [list, topic, seen, started, running],
  );
  // Running only for background work its ended turn left: no turn's timer, the worker's time since it ended.
  const background = running && info?.backgroundJobs !== undefined ? { jobs: info.backgroundJobs, sinceMs: info.backgroundSinceMs } : undefined;
  const gallery = useMemo(() => chatMedia(list, topic), [list, topic]);
  const { found, foundRuns } = useMemo(() => {
    const runs = new Map<string, string>();
    const q = finding?.trim().toLowerCase();
    if (!q || q.length < 2) return { found: [] as string[], foundRuns: runs };
    const fold = (t: string) => t.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase();
    const needle = fold(q);
    // A resolved question finds what each of its menus asked, and a receipt that stands for them all they hold.
    const asked = (m: Message) => (m.questionRun ?? []).filter((r) => r.id !== m.id && (m.answered || isResolvedMenu(r))).map((r) => "\n" + r.text).join("");
    // In chat order over what draws: a folded run's own messages stand in for its first card, so a hit shows once and only inside the window.
    const ids: string[] = [];
    for (const m of messages) {
      const run = drawn.routine.get(m.id);
      for (const part of run ? run.messages : [m]) {
        if (!fold(part.text + "\n" + (part.transcript ?? "") + asked(part)).includes(needle) || ids.includes(part.id)) continue;
        ids.push(part.id);
        if (run) runs.set(part.id, run.id);
      }
    }
    return { found: ids, foundRuns: runs };
  }, [finding, messages, drawn]);

  // Approvals in a row share one panel.
  const places = useMemo(() => groupPlaces(rows.map((row) => ("message" in row ? row.message : {}))), [rows]);

  useEffect(() => {
    store.clearToolDetails();
    setReplyTo(undefined);
    store.replyToProgressItem(undefined);
    setShown(filling(store.state.messages[topic ?? ""] ?? [], 0, OPENING_TEXT));
    setFinding(null);
    setUsage(false);
    setTeamChoices(false);
    bottom.current = true;
    store.markRead(topic);
    store.sendPresence();
    return () => store.clearToolDetails();
  }, [topic]);

  // The rest of the first page, a few screens at a time once the chat has shown.
  useEffect(() => {
    if (shown >= PAGE || !list.length) return;
    // All of it shows: a page, so what arrives next adds to it.
    if (start === 0) return setShown(PAGE);
    let timer = 0;
    // After the frame that shows what is laid out.
    const frame = requestAnimationFrame(() => {
      timer = window.setTimeout(() => setShown((n) => (n >= PAGE ? n : Math.min(PAGE, n + filling(list, n, GROWING_TEXT)))));
    });
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(timer);
    };
  }, [shown, start, list]);

  // Where following the end last put the scroller: its scroll event can
  // arrive after the content grew again, as when pages load, and must not
  // read as the reader leaving the end.
  const followed = useRef(-1);
  const scrollToBottom = useCallback((smooth = false) => {
    const el = scroller.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: smooth ? "smooth" : "auto" });
    followed.current = smooth ? -1 : el.scrollTop;
  }, []);

  // Scrolled up, the message at the top of what shows and where it is on
  // screen: as content changes it is put back there. The browser's own
  // anchoring is off, as it would fight following the end.
  const anchor = useRef<{ id: string; top: number } | undefined>(undefined);
  const mark = useCallback(() => {
    const el = scroller.current;
    anchor.current = undefined;
    if (!el || bottom.current) return;
    const top = el.getBoundingClientRect().top;
    for (const row of el.querySelectorAll<HTMLElement>("[data-message]")) {
      const rect = row.getBoundingClientRect();
      if (rect.bottom > top && rect.height > 0) {
        anchor.current = { id: row.dataset.message!, top: rect.top };
        return;
      }
    }
  }, []);
  // Where holding last put the scroller: its scroll event is not the reader's,
  // and arrives after rows laid out meanwhile, such as earlier ones sized only
  // once on screen, may have moved the message again; the place stays as held.
  const heldTo = useRef(-1);
  const hold = useCallback(() => {
    const el = scroller.current;
    const held = anchor.current;
    if (!el || !held) return mark();
    const row = el.querySelector<HTMLElement>(`[data-message="${CSS.escape(held.id)}"]`);
    if (!row) return mark();
    const moved = row.getBoundingClientRect().top - held.top;
    if (Math.abs(moved) >= 0.5) {
      el.scrollTop += moved;
      heldTo.current = el.scrollTop;
    }
  }, [mark]);

  // Vendetta holds older messages than this browser: once every row held shows,
  // they load as the reader reaches the top, and laid out above, leave what shows in place.
  const older = store.hasOlder(topic);
  const loadingOlder = store.loadingOlder(topic);
  const loadOlder = useCallback(() => {
    if (!store.hasOlder(topic) || store.loadingOlder(topic)) return;
    const total = chat.rowCount(store.state, topic, 0, counting.current);
    if (total > shown) return;
    setShown(total + PAGE);
    store.loadOlder(topic);
  }, [topic, shown]);
  const nearTop = useCallback(() => {
    const el = scroller.current;
    if (!el) return false;
    // A chat that fits needs no scrolling to show more.
    return el.scrollHeight <= el.clientHeight + 1 || (!bottom.current && el.scrollTop < el.clientHeight / 2);
  }, []);
  // A short page that leaves the reader at the top, or a chat that still fits, asks for the next.
  useEffect(() => {
    if (older && !loadingOlder && start === 0 && nearTop()) loadOlder();
  }, [older, loadingOlder, start, nearTop, loadOlder]);

  // Open at the bottom, and follow new content while the reader is there or just sent something.
  const lastId = messages[messages.length - 1]?.id;
  // The newest question still waiting takes 1–9 and Ctrl+Enter, whatever came after it.
  const waitingId = [...messages].reverse().find((m) => !!m.question && !m.answered && !isResolvedMenu(m) && showsButtons(m, shared))?.id;
  // This device ended the turn: marked under it until a newer message.
  const interruptedHere = useApp((s) => !!topic && !!lastId && s.interrupted.get(topic) === lastId) && !running;
  // Vendetta marks the message too, for every device and a reload: the mark then sits under it.
  const marked = drawn.interrupted;
  const interrupted = interruptedHere && !(lastId && marked.has(lastId));
  const lastText = messages[messages.length - 1]?.text;
  // Only this browser's own send takes a scrolled-up reader to the end: owner messages
  // from elsewhere (another device, a relay, an agent's send to the Master) leave them there.
  const lastSentHere = !!lastId?.startsWith("local-");
  useLayoutEffect(() => {
    if (bottom.current || lastSentHere) scrollToBottom();
  }, [lastId, lastText, lastSentHere, scrollToBottom, topic]);
  useEffect(() => {
    if (store.isViewing(topic)) store.markRead(topic);
  }, [lastId, topic]);
  // The bars beneath and late content (images, code, fonts) change heights; keep the bottom in view.
  // A row the reader opens or closes grows in place, below what shows. A chat
  // opened before its agent is known shows its messages only once it is.
  const known = !topic || info !== undefined;
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const observer = new ResizeObserver(() => {
      if (Date.now() < held.current) {
        // No scroll reports where that left the reader.
        const near = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        bottom.current = near;
        setAtBottom(near);
      } else if (bottom.current) scrollToBottom();
      else hold();
    });
    observer.observe(el);
    if (column.current) observer.observe(column.current);
    return () => observer.disconnect();
  }, [scrollToBottom, hold, known]);
  // Scrolled up, what arrives, grows, or leaves the window above, and the
  // pinned strip coming and going, leave what shows where it was on screen.
  useLayoutEffect(() => {
    if (!bottom.current) hold();
  });
  // Opening settles over a moment; follow it while still at the bottom.
  useEffect(() => {
    const timers = [100, 350, 800].map((ms) => setTimeout(() => bottom.current && scrollToBottom(), ms));
    return () => timers.forEach(clearTimeout);
  }, [topic, scrollToBottom]);

  // A reference opens its reply where it is, rendering older messages as needed, or else the chat's end.
  useEffect(() => {
    if (!focus || !topic || !known || focused.current === focus.token) return;
    focused.current = focus.token;
    store.consumeFocus(focus.token);
    void (async () => {
      const id = focus.anchor ? await store.findReply(topic, focus.anchor) : undefined;
      if (!id) {
        if (focus.anchor) store.showToast("That reply isn’t in this chat; showing its end", true);
        bottom.current = true;
        scrollToBottom();
        return;
      }
      const held = store.state.messages[topic] ?? [];
      const index = held.findIndex((m) => m.id === id);
      bottom.current = false;
      setFinding(null);
      setShown((n) => Math.max(n, chat.rowCount(store.state, topic, index, counting.current) + 1));
      setTarget(id);
    })();
  }, [focus, topic, known, scrollToBottom]);
  useEffect(() => {
    if (!target) return;
    const el = scroller.current?.querySelector(`[data-message="${CSS.escape(target)}"]`);
    if (!el) {
      // Folded inside a routine run: open it, and this runs again once the message draws.
      const run = [...drawn.routine.values()].find((r) => r.messages.some((m) => m.id === target));
      if (run && !routineOpen.has(run.id)) setRoutineOpen((open) => new Set(open).add(run.id));
      return;
    }
    bottom.current = false;
    // A reply taller than the chat shows from its start.
    const tall = el.getBoundingClientRect().height > (scroller.current?.clientHeight ?? 0) * 0.8;
    el.scrollIntoView({ block: tall ? "start" : "center" });
    // Held from here: the scroll's own event comes a frame later, and a render
    // before it would put back the row that showed at the end.
    mark();
    setTarget(undefined);
    setFlash(target);
  }, [target, rows, mark, drawn, routineOpen]);
  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => setFlash(undefined), 2400);
    return () => clearTimeout(timer);
  }, [flash]);

  const scrollTo = useCallback((id: string) => {
    const el = scroller.current?.querySelector(`[data-message="${CSS.escape(id)}"]`);
    el?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, []);
  // A hit inside a folded run opens the run first, then scrolls once it draws.
  const afterOpen = useRef<string | undefined>(undefined);
  const jumpTo = useCallback((id: string, run?: string) => {
    if (run && !routineOpenRef.current.has(run)) {
      afterOpen.current = id;
      setRoutineOpen((open) => new Set(open).add(run));
      return;
    }
    scrollTo(id);
  }, [scrollTo]);
  useEffect(() => {
    if (!afterOpen.current) return;
    const id = afterOpen.current;
    afterOpen.current = undefined;
    scrollTo(id);
  }, [routineOpen, scrollTo]);

  useEffect(() => {
    // A new search starts at the newest match.
    setMatch(Math.max(0, found.length - 1));
    if (found.length) jumpTo(found[found.length - 1], foundRuns.get(found[found.length - 1]));
  }, [found, foundRuns, jumpTo]);

  const onReply = useCallback((m: Message) => setReplyTo(m), []);
  const onRead = useCallback((m: Message) => setReading(m), []);
  const clearPending = useCallback(() => setPending([]), []);
  const closePicture = useCallback(() => setPicture(false), []);
  const closeUsage = useCallback(() => setUsage(false), []);
  const closeTeamChoices = useCallback(() => setTeamChoices(false), []);
  const [snoozing, setSnoozing] = useState(false);

  const pluginItems = useChatMenuItems(topic, info ? info.state !== "exited" : true);
  // The bar's menu, as the kit lists it (crates/kit/src/chat_menu.rs `bar`); web draws no quick actions.
  const barIcons: Partial<Record<ChatAction, ReactNode>> = {
    interrupt: <Hand size={15} />,
    voiceMode: <AudioLines size={15} />,
    photos: <Images size={15} />,
    refresh: <RotateCw size={15} />,
    search: <Search size={15} />,
    usage: <Gauge size={15} />,
    terminal: <SquareTerminal size={15} />,
    agents: <Users size={15} />,
    pin: <PinIcon size={15} />,
    unpin: <PinOff size={15} />,
    mute: <BellOff size={15} />,
    unmute: <Bell size={15} />,
    teamUpdatesOn: <BellRing size={15} />,
    teamUpdatesOff: <BellMinus size={15} />,
    read: <MailOpen size={15} />,
    ...lifecycleIcons,
    keep: <Bookmark size={15} />,
    unkeep: <BookmarkOff size={15} />,
    ephemeral: <Flame size={15} />,
    notEphemeral: <Lasting size={15} />,
    rename: <Pencil size={15} />,
    managers: <UsersRound size={15} />,
    teamChoices: <SlidersHorizontal size={15} />,
    newInTeam: <UserPlus size={15} />,
    picture: <ImageIcon size={15} />,
    start: <Play size={15} />,
    restart: <RefreshCw size={15} />,
    pause: <StopCircle size={15} />,
    stop: <StopCircle size={15} />,
    delete: <Trash2 size={15} />,
  };
  const barRun = (action: ChatAction) => {
    switch (action) {
      case "interrupt":
        return topic && void store.interruptAgent(topic);
      case "voiceMode":
        return store.startVoiceMode(topic);
      case "photos":
        return setPhotos(true);
      case "refresh":
        return refreshPull.trigger();
      case "search":
        return setFinding("");
      case "usage":
        return setUsage(true);
      case "terminal":
        return topic && store.inspect(topic);
      case "agents":
        return store.send("/agents");
    }
    if (!topic) return;
    switch (action) {
      case "pin":
      case "unpin":
        return void store.pinAgent(topic, action === "pin");
      case "mute":
      case "unmute":
        return void store.muteAgent(topic, action === "mute");
      case "teamUpdatesOn":
      case "teamUpdatesOff":
        return void store.setTeamUpdates(topic, action === "teamUpdatesOn");
      case "read":
        return store.markReadAll({ chats: [topic] });
      case "unsnooze":
      case "settle":
      case "unsettle":
        return runLifecycle(action, topic);
      case "snooze":
        return setSnoozing(true);
      case "keep":
      case "unkeep":
        return void store.keepAgent({ topic }, action === "keep");
      // Ephemeral and kept exclude each other: Vendetta clears the other.
      case "ephemeral":
      case "notEphemeral":
        return void store.ephemeralAgent({ topic }, action === "ephemeral");
      case "rename":
        return setConfirm(renameConfirmation(topic));
      case "managers":
        return store.editManagers(topic);
      case "teamChoices":
        return setTeamChoices(true);
      case "newInTeam":
        return setAddingToTeam(true);
      case "picture":
        return setPicture(true);
      case "start":
        return info?.declared && void store.startDeclared(info.declared.folder, info.declared.id, name);
      case "restart":
        return void restartAgent(topic, setConfirm);
      case "pause":
        return info && setConfirm(stopConfirmation(info));
      case "stop":
        return setConfirm({
          title: "Stop this agent?",
          message: "The agent process exits; its conversation is kept and resumes with your next prompt or from History.",
          confirm: "Stop agent",
          danger: true,
          onConfirm: () => void store.stopAgent(topic),
        });
      case "delete":
        return setConfirm(deleteConfirmation([chatTarget(topic)]));
    }
  };
  const agentPinned = useApp((s) => !!topic && s.state.pinned.agents.includes(topic));
  const barPending: ChatAction[] = [
    ...(interrupting ? (["interrupt"] as const) : []),
    ...(mutingThis ? (["mute"] as const) : []),
    ...(teamUpdatingThis ? (["teamUpdates"] as const) : []),
    ...(keepingThis ? (["keep"] as const) : []),
    ...(ephemeraling ? (["ephemeral"] as const) : []),
    ...(starting ? (["start"] as const) : []),
    ...(restarting ? (["restart"] as const) : []),
    ...(stopRequested ? (["stop"] as const) : []),
    ...(deletingThis ? (["delete"] as const) : []),
  ];
  // A manager's team counts too: asked again only as the chats change.
  const barUnread = useMemo(() => unreadCount > 0 || (!!topic && !!info?.manager && store.hasUnread({ chats: [topic] })), [unreadCount, topic, info?.manager, state]);
  const barPendingKey = barPending.join(" ");
  // Worked out again only when what it reads changes, not on each frame that redraws the chat.
  const barSections = useMemo(
    () => chatMenu(info, { voiceMode: voiceOn, unread: barUnread, unreachable: !!away, pinned: agentPinned, root: !topic, pending: barPendingKey ? (barPendingKey.split(" ") as ChatAction[]) : [] }, {}, "bar"),
    [info, voiceOn, barUnread, away, agentPinned, topic, barPendingKey],
  );
  // A waiting update, which leads the menu, is counted on its button.
  const barBadge = barSections.some((section) => section.some((item) => item.badge));
  const barItem = ({ action, title: label, destructive, enabled, badge, checked }: ChatMenuItem): MenuItem[] => {
    if (action === "plugins") return pluginItems;
    if (action === "snooze" && topic) return [snoozeItem(topic, label, () => setSnoozing(true))];
    const item: MenuItem = { label, icon: barIcons[action], danger: destructive, disabled: !enabled, badge: badge ?? undefined, checked, onSelect: () => barRun(action) };
    if ((action === "stop" || action === "pause") && topic) return [stopItem(topic, stopControl, item, forcing, setConfirm)];
    return [item];
  };
  // On a phone the header has no room for the View switch: its three choices lead the menu.
  const phone = usePhone();
  const viewItems: MenuItem[] =
    phone && topic && !info?.start
      ? [
          ...(["reply", "normal", "all"] as const).map((mode) => ({ label: `View: ${mode[0].toUpperCase()}${mode.slice(1)}`, selected: chatMode === mode, checked: chatMode === mode, onSelect: () => store.setChatMode(mode) })),
        ]
      : [];
  const barItems = barSections.flatMap((section, i) => [...(i ? [separator] : []), ...section.flatMap(barItem)]);
  const menuItems = [...viewItems, ...(viewItems.length && barItems.length ? [separator] : []), ...barItems];

  if (topic && !info) {
    return (
      <main className="chat chat--empty">
        {opening ? (
          // Create replied before the chat arrived: it starts, as its own chat will say.
          <Empty icon={<Spinner size={22} label={opening.title} />} title={opening.title} />
        ) : synced && !carrying ? (
          <Empty title="This chat is gone">The agent’s chat was removed. Pick another from the list.</Empty>
        ) : (
          <Empty icon={<Spinner size={22} label="Loading the chat" />} title="Loading the chat" />
        )}
      </main>
    );
  }
  // Nothing reads as empty while the chats, a resumed transcript, or a starting agent are still loading.
  // A new agent's start says itself above the composer.
  const loading = !synced ? "Loading the chat" : awaitingHistory ? "Loading history" : info?.state === "starting" && !info.start ? stateLabel.starting : undefined;

  const voiceHere = voiceTopic !== null && (voiceTopic || undefined) === topic;
  // The command screen's line stands for voice mode there.
  const voiceElsewhere = voiceTopic !== null && !voiceHere && !command && !beside;

  return (
    <main
      className={cx("chat", dropping && "is-dropping")}
      aria-label={name}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes("Files")) {
          e.preventDefault();
          setDropping(true);
        }
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDropping(false);
      }}
      onDrop={async (e) => {
        if (!e.dataTransfer.files.length) return;
        e.preventDefault();
        setDropping(false);
        setPending(await prepareFiles([...e.dataTransfer.files], 0));
      }}
    >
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
              <RowHost place={place} away={away} sandbox={info?.sandbox} />
            </span>
          </div>
          <p>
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
          <Button variant="ghost" label="Search in chat" icon={<Search size={18} />} onClick={() => setFinding((f) => (f === null ? "" : null))} pressed={finding !== null} />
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
      <div ref={pinsRef}>{topic && info?.pins?.length ? <PinnedStrip topic={topic} pins={info.pins} onOpen={setPinned} /> : null}</div>
      {finding !== null && (
        <FindBar
          query={finding}
          setQuery={setFinding}
          count={found.length}
          index={match}
          move={(step) => {
            if (!found.length) return;
            const next = (match + step + found.length) % found.length;
            setMatch(next);
            jumpTo(found[next], foundRuns.get(found[next]));
          }}
          done={() => setFinding(null)}
        />
      )}
      <ConnectionBanner />
      {info?.state === "approval" && <ApprovalBanner project={project} call={(info.tools ?? []).filter((t) => !t.done).at(-1)} answerable={messages.some((m) => m.approval && !m.approval.decision && showsButtons(m, shared))} />}
      <div
        className="chat__scroll"
        // Laying out the rest of its first page after opening.
        data-growing={shown < PAGE && start > 0 ? "" : undefined}
        ref={scroller}
        onClickCapture={(e) => {
          if ((e.target as Element).closest(".thinking.is-toggle, .more-button, .asked__line, .live-edit__toggle, .tool-call__toggle")) held.current = Date.now() + 1000;
        }}
        onScroll={(e) => {
          const el = e.currentTarget;
          if (bottom.current && Math.abs(el.scrollTop - followed.current) < 1) {
            if (el.scrollHeight - el.scrollTop - el.clientHeight >= 1) scrollToBottom();
            return;
          }
          const near = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
          bottom.current = near;
          if (near !== atBottom) setAtBottom(near);
          if (Math.abs(el.scrollTop - heldTo.current) < 1) {
            // Holding moved it: the anchor is where it was held, not where this finds it.
            heldTo.current = -1;
            hold();
          } else mark();
          if (start === 0 && nearTop()) loadOlder();
        }}
      >
        <div className={cx("chat__column", !refreshPull.pulling && "is-pulled")} ref={column} style={refreshPull.shift ? { translate: `0 ${-refreshPull.shift}px` } : undefined}>
          {start > 0 && (
            <button type="button" className="btn btn--secondary btn--sm earlier" onClick={() => setShown((n) => n + PAGE)}>
              Show earlier messages
            </button>
          )}
          {start === 0 && older && (
            <div className="older" data-testid="older-messages" aria-hidden={!loadingOlder}>
              {loadingOlder && (
                <>
                  <Spinner size={14} label="Loading earlier messages" /> Loading earlier messages
                </>
              )}
            </div>
          )}
          {topic && info?.history && <HistoryUnread topic={topic} state={info.history} above={messages.length > 0} />}
          {!messages.length && !info?.history && loading && <Empty icon={<Spinner size={22} label={loading} />} title={loading} />}
          {!messages.length && !info?.history && !loading && away && <Empty title={`${away.name} can't be reached`}>{pairedWorker ? undefined : direct ? "Its messages show once the coordinator is back." : "Its messages show once it links again."}</Empty>}
          {!messages.length && !info?.history && !loading && !info?.start && !away && (
            <Empty title="No messages yet">
              {!topic ? "Vendetta commands go here." : info?.ended ? null : "Send a prompt to start."}
            </Empty>
          )}
          {rows.map((row, index) => {
            const place = places[index] ?? "none";
            const first = rowMessages(row)[0];
            const newDay = drawn.days[index];
            const run = "message" in row ? drawn.routine.get(row.message.id) : undefined;
            const render = (message: Message, own = drawn.looks.get(message.id)) => {
              const look = own;
              return look && (
              <MessageRow
                key={message.id}
                message={message}
                look={look}
                latest={message.id === lastId}
                waiting={message.id === waitingId}
                running={running}
                gallery={gallery}
                highlighted={found[match] === message.id}
                referenced={flash === message.id}
                onReply={onReply}
                onRead={onRead}
                onJump={jumpTo}
                place={"message" in row && row.message === message ? place : "none"}
                shared={shared}
              />
              );
            };
            return (
              <div key={row.id} className="chat__item">
                {newDay && (
                  <div className="day">
                    <span>{dayLabel(first.ts)}</span>
                  </div>
                )}
                {run ? (
                  <RoutineRunRow run={run} open={routineOpen.has(run.id)} onToggle={() => setRoutineOpen((open) => { const next = new Set(open); if (!next.delete(run.id)) next.add(run.id); return next; })}>
                    {run.messages.map((m) => render(m, run.looks.get(m.id)))}
                  </RoutineRunRow>
                ) : (
                  "message" in row && render(row.message)
                )}
                {rowMessages(row).some((m) => marked.has(m.id)) && <InterruptedMark />}
              </div>
            );
          })}
          {interrupted && <InterruptedMark />}
        </div>
      </div>
      {!atBottom && (
        <button
          type="button"
          className="jump"
          onClick={() => {
            bottom.current = true;
            scrollToBottom(true);
          }}
          aria-label="Jump to latest"
          title="Jump to latest"
        >
          <ArrowDown size={18} />
          <UnreadBadge count={unreadCount} />
        </button>
      )}
      <div className="chat__bottom">
        {refreshPull.indicator}
        {voiceElsewhere && <VoicePill />}
        {speakingHere && !voiceHere && !command && !beside && <ListenBar />}
        {topic && info?.start && <StartCard topic={topic} start={info.start} />}
        {topic && hasQueue && !running && !away && <QueueBar topic={topic} />}
        {(running || !!progress) && <WorkingBar working={running} since={running ? since : undefined} progress={progress} topic={topic} queued={topic && hasQueue && running && !queuedItems ? topic : undefined} background={background} accessory={!voiceHere && !blocked && !away ? <ComposerModes topic={topic} compact /> : undefined} />}
        {topic && !away && <QueuedCards topic={topic} running={running} waitingOnly={!running && hasQueue} />}
        {topic && info?.subagents?.length ? <SubagentStrip subagents={info.subagents} /> : null}
        {topic && info?.ended && info.state === "exited" ? (
          <div className="shared-line ended-line" role="status">
            <span>{info.ended}</span>
            <Button size="sm" variant="danger" icon={<Trash2 size={14} />} onClick={() => setConfirm(deleteConfirmation([chatTarget(topic)]))}>
              Delete
            </Button>
          </div>
        ) : away ? (
          <div className="shared-line" role="status">
            <Server size={14} aria-hidden />
            <span>{awayNote}</span>
          </div>
        ) : shared && blocked ? (
          <SharedInputLine shared={shared} />
        ) : voiceHere ? (
          <VoicePanel />
        ) : (
          <Composer
            topic={topic}
            replyTo={replyTo}
            setReplyTo={setReplyTo}
            progressReply={progressReply}
            running={running}
            queuing={!!startView?.queues}
            pending={pending}
            clearPending={clearPending}
            onUsage={() => {
              if (inspectorRoom) {
                store.showInspectorView("usage", topic);
                store.toggleInspector(true);
              } else setUsage(true);
            }}
          />
        )}
      </div>
      {dropping && <div className="drop-hint">Drop files to attach</div>}
      {reading && <Reader message={reading} onClose={() => setReading(undefined)} />}
      {photos && <ChatPhotos items={gallery} onClose={() => setPhotos(false)} />}
      {picture && topic && <ChatPictureDialog topic={topic} onClose={closePicture} />}
      {usage && topic && <UsageDialog topic={topic} onClose={closeUsage} />}
      {teamChoices && topic && <TeamChoicesDialog topic={topic} onClose={closeTeamChoices} />}
      {snoozing && topic && <SnoozeDialog topic={topic} onClose={() => setSnoozing(false)} />}
      {addingToTeam && topic && <NewChat project={project} inTeam={topic} onClose={() => setAddingToTeam(false)} />}
      {pinned && <PageViewer page={{ id: pinned.blob, fileName: `${pinned.page}.html` }} topic={topic} title={pinned.title} onClose={() => setPinned(undefined)} />}
      {confirm && <ConfirmDialog confirmation={confirm} onClose={() => setConfirm(undefined)} />}
    </main>
  );
}

/** Where the owner cut an agent's turn short. */
function InterruptedMark() {
  return (
    <p className="interrupted-mark" role="status">
      <Square size={10} fill="currentColor" aria-hidden /> Interrupted
    </p>
  );
}
