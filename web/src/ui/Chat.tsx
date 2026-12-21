// One conversation: its messages, the bars beneath them, and the composer.
import { ArrowDown, Server, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import * as chat from "../kit/chatState";
import { displayName, unread } from "../kit/chatState";
import { type Message, type Pin, rowMessages, stateLabel, topicPlace, unreachableWorker } from "../kit/models";
import { isResolvedMenu, showsButtons } from "../kit/question";
import { type RowFacts, rowLook, teamWords } from "../kit/rowLook";
import { type ChatAction as ShareAction, allows, inputBlocked } from "../kit/sharing";
import { above, isManager } from "../kit/teams";
import { providerName } from "../kit/usage";
import { groupPlaces } from "../kit/approval";
import type * as Wire from "../kit/wire";
import { type Outgoing, store, useApp, voiceModeOn } from "../model/store";
import { chatMedia } from "../model/viewer";
import { ApprovalBanner, ConnectionBanner, FindBar, ListenBar, QueueBar, QueuedCards, WorkingBar } from "./Bars";
import { ChatPictureDialog } from "./ChatPicture";
import { Composer, ComposerModes, prepareFiles } from "./Composer";
import { ChatPhotos } from "./Media";
import { MessageRow, RoutineRunRow } from "./MessageRow";
import { NewChat } from "./NewChat";
import { PageViewer } from "./Pages";
import { PinnedStrip } from "./Pins";
import { StartCard, useStartView } from "./Start";
import { SubagentStrip } from "./Subagents";
import { TeamChoicesDialog } from "./TeamChoices";
import { UsageDialog } from "./Usage";
import { VoicePanel, VoicePill } from "./Voice";
import { SharedInputLine } from "./Sharing";
import { useAgentFacts } from "./agentFacts";
import { chatTarget, deleteConfirmation } from "./chatActions";
import { Button, type Confirmation, ConfirmDialog, Empty, Spinner, UnreadBadge, cx } from "./common";
import { SnoozeDialog } from "./lifecycle";
import { OPENING_TEXT, filling } from "./opening";
import { usePullUpToRefresh } from "./touch";
import { ChatHeader } from "./chat/ChatHeader";
import { useChatBarMenu } from "./chat/chatBarMenu";
import { HistoryUnread, InterruptedMark, Reader, dayLabel } from "./chat/Reader";
import { PAGE, useChatScroll } from "./chat/useChatScroll";

export { Reader };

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
    const t = topic ? s.state.topics[topic] : undefined;
    if (!topic || !t) return "";
    const flags = {
      deleting: s.deleting.has(topic),
      stopping: s.stopping.has(topic) || t.stoppingMs !== undefined,
      force_stopping: s.forceStopping.has(topic),
      restarting: s.restarting.has(topic),
      interrupting: s.interrupting.has(topic),
      renaming: s.renaming.has(topic),
      muting: s.muting.has(topic),
      keeping: s.keeping.has(topic),
      team_updating: s.teamUpdating.has(topic),
    };
    return JSON.stringify({ state: "idle", header: true, muted: !!t.muted, kept: !!t.kept, busy: flags });
  });
  const busyMark = busyFacts ? rowLook(JSON.parse(busyFacts) as RowFacts).mark : null;
  const busy = busyMark?.kind === "busy" ? busyMark.label : undefined;
  const interrupting = useApp((s) => !!topic && s.interrupting.has(topic));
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
  const [pending, setPending] = useState<Outgoing[]>([]);
  const [dropping, setDropping] = useState(false);
  const [pinned, setPinned] = useState<Pin>();
  const [snoozing, setSnoozing] = useState(false);
  const pinsRef = useRef<HTMLDivElement>(null);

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
    store.markRead(topic);
    store.sendPresence();
    return () => store.clearToolDetails();
  }, [topic, setReplyTo]);

  const lastId = messages[messages.length - 1]?.id;
  // The newest question still waiting takes 1–9 and Ctrl+Enter, whatever came after it.
  const waitingId = [...messages].reverse().find((m) => !!m.question && !m.answered && !isResolvedMenu(m) && showsButtons(m, shared))?.id;
  // This device ended the turn: marked under it until a newer message.
  const interruptedHere = useApp((s) => !!topic && !!lastId && s.interrupted.get(topic) === lastId) && !running;
  // Vendetta marks the message too, for every device and a reload: the mark then sits under it.
  const marked = drawn.interrupted;
  const interrupted = interruptedHere && !(lastId && marked.has(lastId));
  const lastText = messages[messages.length - 1]?.text;
  const known = !topic || info !== undefined;
  const clearSearch = useCallback(() => setFinding(null), []);

  const scroll = useChatScroll({
    topic,
    known,
    list,
    drawn,
    shown,
    setShown,
    counting,
    lastId,
    lastText,
    routineOpen,
    setRoutineOpen,
    routineOpenRef,
    found,
    foundRuns,
    setMatch,
    clearSearch,
  });
  // Pulled up past the newest message, or Refresh in the menu: the chat rereads, as on iOS.
  const refreshPull = usePullUpToRefresh(() => store.refreshAll(), scroll.scroller);

  const onReply = useCallback((m: Message) => setReplyTo(m), [setReplyTo]);
  const onRead = useCallback((m: Message) => setReading(m), []);
  const clearPending = useCallback(() => setPending([]), []);
  const closePicture = useCallback(() => setPicture(false), []);
  const closeUsage = useCallback(() => setUsage(false), []);
  const closeTeamChoices = useCallback(() => setTeamChoices(false), []);

  const { menu, menuItems, barBadge, updateLabel } = useChatBarMenu({
    topic,
    info,
    state,
    name,
    away: !!away,
    voiceOn,
    chatMode,
    unreadCount,
    starting,
    interrupting,
    onRefresh: () => refreshPull.trigger(),
    onPhotos: () => setPhotos(true),
    onSearch: () => setFinding(""),
    onUsage: () => setUsage(true),
    onSnooze: () => setSnoozing(true),
    onTeamChoices: () => setTeamChoices(true),
    onNewInTeam: () => setAddingToTeam(true),
    onPicture: () => setPicture(true),
    onConfirm: setConfirm,
  });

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
      <ChatHeader
        topic={topic}
        info={info}
        name={name}
        provider={provider}
        place={place}
        away={away}
        busy={busy}
        starting={starting}
        stoppedEntry={stoppedEntry}
        can={can}
        project={project}
        harnessModel={harnessModel}
        team={team}
        command={command}
        beside={beside}
        inspector={inspector}
        inspectorRoom={inspectorRoom}
        chatMode={chatMode}
        voiceOn={voiceOn}
        finding={finding}
        onToggleFinding={() => setFinding((f) => (f === null ? "" : null))}
        menu={menu}
        menuItems={menuItems}
        barBadge={barBadge}
        updateLabel={updateLabel}
      />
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
            scroll.jumpTo(found[next], foundRuns.get(found[next]));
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
        ref={scroll.scroller}
        onClickCapture={(e) => {
          if ((e.target as Element).closest(".thinking.is-toggle, .more-button, .asked__line, .live-edit__toggle, .tool-call__toggle")) scroll.holdOnToggle();
        }}
        onScroll={scroll.onScroll}
      >
        <div className={cx("chat__column", !refreshPull.pulling && "is-pulled")} ref={scroll.column} style={refreshPull.shift ? { translate: `0 ${-refreshPull.shift}px` } : undefined}>
          {start > 0 && (
            <button type="button" className="btn btn--secondary btn--sm earlier" onClick={() => setShown((n) => n + PAGE)}>
              Show earlier messages
            </button>
          )}
          {start === 0 && scroll.older && (
            <div className="older" data-testid="older-messages" aria-hidden={!scroll.loadingOlder}>
              {scroll.loadingOlder && (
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
            const rowPlace = places[index] ?? "none";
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
                  referenced={scroll.flash === message.id}
                  onReply={onReply}
                  onRead={onRead}
                  onJump={scroll.jumpTo}
                  place={"message" in row && row.message === message ? rowPlace : "none"}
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
      {!scroll.atBottom && (
        <button
          type="button"
          className="jump"
          onClick={scroll.jumpToLatest}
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
