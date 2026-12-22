// Lines around the chat: connection, approval, find, working state and Progress,
// the queue, and the listening player.
import { ChevronDown, ChevronUp, GripVertical, Hand, ListOrdered, Lock, Pause, Pencil, Play, RotateCcw, RotateCw, Search, Server, SkipBack, Trash2, TriangleAlert, WifiOff, X } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import * as chat from "../kit/chatState";
import type { MessageQueue, QueueItem } from "../kit/chatState";
import { queuedEdited, queuedShown } from "../kit/mentions";
import { type ToolCall, elapsedText, toolText } from "../kit/models";
import type { Progress, ProgressItem } from "../kit/wire";
import { clock } from "../kit/time";
import { backgroundWords } from "../kit/support";
import { Speaker } from "../model/speech";
import { readLocal, writeLocal } from "../model/storage";
import { store, useApp } from "../model/store";
import { CANCEL_WAITING, SEND_NOW } from "./MessageRow";
import { Button, Dialog, Spinner, cx } from "./common";
import { ProgressList, ProgressMark } from "./Progress";

/** The link when it is not online, as iOS words it: above the chat list and in a chat. */
export function ConnectionBanner() {
  const link = useApp((s) => s.link);
  const refreshing = useApp((s) => s.isRefreshing);
  const direct = useApp((s) => s.direct);
  const outdated = useApp((s) => s.workerOutdated);
  // A quick reconnect, as after a refresh or coming back to the page, shows nothing.
  const connecting = link.kind === "connecting";
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    setSlow(false);
    if (!connecting) return;
    const timer = setTimeout(() => setSlow(true), 1500);
    return () => clearTimeout(timer);
  }, [connecting]);
  // A refresh asked for shows at once, until the full state arrives.
  if (refreshing && (link.kind === "online" || link.kind === "connecting"))
    return (
      <div className="banner" role="status">
        <Spinner size={14} label="Refreshing" /> Refreshing
      </div>
    );
  // The coordinator is not answering: a worker serves directly, until it is back.
  // An install replaced the worker's binary while it ran: it asks for a restart.
  if (link.kind === "online" && (direct || outdated))
    return (
      <>
        {direct && <DirectBanner name={direct.name} />}
        {outdated && <OutdatedBanner />}
      </>
    );
  if (link.kind === "online" || link.kind === "idle") return null;
  if (link.kind === "connecting")
    return slow ? (
      <div className="banner" role="status">
        <Spinner size={14} /> Connecting…
      </div>
    ) : null;
  if (link.kind === "waiting")
    return (
      <button type="button" className="banner banner--button" onClick={() => store.reconnectNow()}>
        <WifiOff size={14} aria-hidden /> {link.seconds < 2 ? "Reconnecting…" : "Offline · tap to retry"}
      </button>
    );
  return (
    <div className="banner banner--error" role="alert">
      <Lock size={14} aria-hidden /> {link.message}
    </div>
  );
}

/** "Direct to NAME", which says why when tapped, as iOS does. */
function DirectBanner({ name }: { name: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="banner banner--button" role="status" onClick={() => setOpen(true)}>
        <Server size={14} aria-hidden /> Direct to {name}
      </button>
      {open && (
        <Dialog title={`Direct to ${name}`} onClose={() => setOpen(false)}>
          <p>
            Your coordinator isn’t answering, so this browser talks to {name} directly. It moves back once the coordinator answers.
          </p>
        </Dialog>
      )}
    </>
  );
}

/** "Restart the worker", which says how when tapped, as iOS does. */
function OutdatedBanner() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" className="banner banner--button banner--error" role="status" onClick={() => setOpen(true)}>
        <RotateCw size={14} aria-hidden /> Restart the worker: it runs the old build
      </button>
      {open && (
        <Dialog title="Restart the worker" onClose={() => setOpen(false)}>
          <p>
            Vendetta was updated while the worker ran, so it still runs the old build. Restart it on your computer, on Linux with <code>systemctl --user restart vendetta-notify</code>, on a Mac with <code>launchctl kickstart -k gui/$(id -u)/dev.vendetta.notify</code>
          </p>
        </Dialog>
      )}
    </>
  );
}

/** Approvals are the owner's alone: in the provider terminal, or on the chat's approval card when the dialog has one. A compact card with the call it holds, when known. */
export function ApprovalBanner({ project, call, answerable }: { project?: string; call?: ToolCall; answerable?: boolean }) {
  return (
    <div className="approval" role="alert">
      <span className="approval__kicker">
        <span className="state-dot tone-alarm" style={{ width: 9, height: 9 }} aria-hidden />
        <strong>Approval required</strong>
        {project && <span className="approval__project">{project}</span>}
      </span>
      {call && <code className="approval__call">{toolText(call)}</code>}
      <p>
        <Hand size={14} aria-hidden /> {answerable ? "Answer it below, or in the agent’s terminal." : "Answer it in the agent’s terminal. Messages you send wait until its call is done."}
      </p>
    </div>
  );
}

/** Search within one chat: how many messages match, and stepping between them. */
export function FindBar({ query, setQuery, count, index, move, done }: { query: string; setQuery: (q: string) => void; count: number; index: number; move: (step: number) => void; done: () => void }) {
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => field.current?.focus(), []);
  return (
    <div className="find" role="search">
      <Search size={15} aria-hidden />
      <input
        ref={field}
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="Search in chat"
        aria-label="Search in chat"
        onKeyDown={(e) => {
          if (e.key === "Enter") move(e.shiftKey ? 1 : -1);
          if (e.key === "Escape") done();
        }}
      />
      <span className="find__count num" aria-live="polite">
        {query.trim().length >= 2 ? (count ? `${index + 1} of ${count}` : "No matches") : ""}
      </span>
      <Button variant="ghost" size="sm" label="Older match" icon={<ChevronUp size={16} />} onClick={() => move(-1)} disabled={!count} />
      <Button variant="ghost" size="sm" label="Newer match" icon={<ChevronDown size={16} />} onClick={() => move(1)} disabled={!count} />
      <Button variant="ghost" size="sm" label="Close search" icon={<X size={16} />} onClick={done} />
    </div>
  );
}

export function Dots() {
  return (
    <span className="dots" aria-hidden>
      <span />
      <span />
      <span />
    </span>
  );
}

/** How long the turn has run, ticking each second. */
function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  return <span className="working__elapsed num">{elapsedText(now - since)}</span>;
}

/** Background work's line: its jobs and the time since its turn ended, by the worker, so it reads the same on every open. */
function BackgroundLabel({ jobs, sinceMs }: { jobs: number; sinceMs?: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, []);
  return <span className="working__label">{backgroundWords(jobs, sinceMs, now)}</span>;
}

/** Fewer characters than this fit beside the counts: the strip shows the item's mark alone. */
const FOCUS_MIN_TEXT = 40;

/** The strip's item: its mark and its text, which takes the room left and ends in an ellipsis; only its mark when a few characters would not fit. */
function FocusItem({ item }: { item: ProgressItem }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [markOnly, setMarkOnly] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    // The span takes all the room left, so its own width says how much the text has, shown or not.
    const measure = () => setMarkOnly(el.clientWidth - 18 < FOCUS_MIN_TEXT);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return (
    <span ref={ref} className={cx("working__focus", markOnly && "is-mark-only")} title={item.text}>
      <ProgressMark status={item.status} />
      <span className="working__step">{item.text}</span>
    </span>
  );
}

/**
 * The line above the composer: while the agent works, Working and how long,
 * then its Progress (done/total and the item in progress, else the next, else
 * the last done, and how many are blocked); with a plan and the agent not
 * working, the Progress alone. It opens to the whole plan.
 */
export function WorkingBar({ working, progress, topic, accessory, since, label = "Working", queued, background }: { working: boolean; progress?: Progress; topic?: string; accessory?: ReactNode; since?: number; label?: string; queued?: string; background?: { jobs: number; sinceMs?: number } }) {
  const [expanded, setExpanded] = useState<boolean>(() => readLocal("progressExpanded", false));
  const opens = !!progress && !!topic;
  // The plan as one line, as the kit counts it.
  const bar = useMemo(() => (topic ? chat.planBar(store.state, topic) : undefined), [topic, progress]);
  const blocked = bar?.blocked ? progress?.summary.blocked ?? 1 : 0;
  // The step is the kit's (none once the plan is done); its status mark is the plan's item for it.
  const focus = bar?.step && progress ? progress.summary.now ?? progress.summary.next : undefined;
  return (
    <div className={cx("working", !working && "is-idle")}>
      <div className="working__line">
        <button
          type="button"
          className="working__toggle"
          disabled={!opens}
          aria-expanded={opens ? expanded : undefined}
          aria-label={opens ? (expanded ? "Hide Progress" : "Show Progress") : undefined}
          onClick={() => {
            setExpanded(!expanded);
            writeLocal("progressExpanded", !expanded);
          }}
        >
          {working && <Dots />}
          {working && background ? <BackgroundLabel jobs={background.jobs} sinceMs={background.sinceMs} /> : <span className="working__label">{working ? label : "Plan"}</span>}
          {working && !background && since !== undefined && <Elapsed since={since} />}
          {bar && (
            <>
              <span className="working__count num" role="img" aria-label={`${bar.done} of ${bar.total} done`}>
                {bar.done}/{bar.total}
              </span>
              {blocked > 0 && (
                <span className="working__blocked" title={`${blocked} blocked`}>
                  <span className="working__blocked-full">{blocked} blocked</span>
                  <span className="working__blocked-short" aria-hidden>
                    <TriangleAlert size={12} aria-hidden />
                    <span className="num">{blocked}</span>
                  </span>
                </span>
              )}
              {focus && <FocusItem item={focus} />}
            </>
          )}
          {opens && <ChevronUp size={14} className={cx("working__chevron", expanded && "is-open")} aria-hidden />}
        </button>
        {/* While the agent works, the line counts what is queued, as on iOS; the queue bar waits for the turn to end. */}
        {queued && <QueueCount topic={queued} />}
        {accessory}
      </div>
      {expanded && opens && (
        <div className="working__plan">
          <ProgressList progress={progress} topic={topic} replyable={() => true} />
        </div>
      )}
    </div>
  );
}

/** Messages waiting for the end of the agent's turn: one line that opens the queue. */
/** What a chat's queue holds, in one phrase, as iOS's `QueueCount.summary`. */
export function queueSummary(queue: MessageQueue | undefined, dropped: number): string {
  const count = queue?.items.length ?? 0;
  if (dropped && !count) return `${dropped} queued lost in a restart`;
  if (queue?.paused) return `Queue paused · ${count}`;
  if (!count) return "Sending the last queued message";
  return count === 1 ? "1 queued" : `${count} queued`;
}

/** The working line's queue: "· 2 queued", opening the queue; short on a narrow screen. */
function QueueCount({ topic }: { topic: string }) {
  const queue = useApp((s) => s.state.queues[topic]);
  const dropped = useApp((s) => s.state.droppedQueues[topic]?.length ?? 0);
  const [open, setOpen] = useState(false);
  const summary = queueSummary(queue, dropped);
  const count = queue?.items.length ? queue.items.length : dropped || 1;
  return (
    <>
      <button type="button" className={cx("working__queue", (queue?.paused || dropped > 0) && "is-warning")} aria-label={summary} title={summary} onClick={() => setOpen(true)}>
        <span aria-hidden>·</span>
        <span className="working__queue-full" aria-hidden>
          {summary}
        </span>
        <span className="working__queue-short num" aria-hidden>
          {queue?.paused ? <Pause size={12} /> : <ListOrdered size={12} />}
          {count}
        </span>
      </button>
      {open && <QueueDialog topic={topic} onClose={() => setOpen(false)} />}
    </>
  );
}

export function QueueBar({ topic }: { topic: string }) {
  const queue = useApp((s) => s.state.queues[topic]);
  const dropped = useApp((s) => s.state.droppedQueues[topic]?.length ?? 0);
  const [open, setOpen] = useState(false);
  const summary = queueSummary(queue, dropped);
  return (
    <>
      <button type="button" className={cx("queue-bar", (queue?.paused || dropped > 0) && "is-warning")} onClick={() => setOpen(true)}>
        {queue?.paused ? <Pause size={15} aria-hidden /> : <ListOrdered size={15} aria-hidden />}
        <span className="queue-bar__summary">{summary}</span>
        {queue?.items[0] && <span className="queue-bar__next">{queuedShown(queue.items[0].text)}</span>}
        <ChevronUp size={14} aria-hidden />
      </button>
      {open && <QueueDialog topic={topic} onClose={() => setOpen(false)} />}
    </>
  );
}

/** What the chat's agent has not read yet, one card each above the composer, as the kit lists them: Send now, Edit, and ✕ take one back. */
export function QueuedCards({ topic, running, waitingOnly = false }: { topic: string; running: boolean; waitingOnly?: boolean }) {
  const queue = useApp((s) => s.state.queues[topic]);
  const messages = useApp((s) => s.state.messages[chat.key(topic)]);
  // The array changes in place; what the cards read of it is each owner message's receipt.
  const waitingKey = useApp((s) => (s.state.messages[chat.key(topic)] ?? []).map((m) => (m.from === "owner" ? `${m.id}${m.receipt ?? ""}${m.cancellable ? "c" : ""}${m.text}` : "")).join("|"));
  const deliversNow = useApp((s) => {
    if (s.link.kind !== "online") return false;
    const provider = s.state.topics[topic]?.provider ?? s.history?.find((e) => e.topic === topic)?.provider;
    return !!provider && !!s.harnesses.find((h) => h.id === provider)?.capabilities.includes("delivers_now");
  });
  const [open, setOpen] = useState(false);
  const [all, setAll] = useState(false);
  const [busy, setBusy] = useState<string>();
  const drawn = useMemo(() => chat.queued(store.state, topic, running, deliversNow), [topic, queue, waitingKey, running, deliversNow]);
  // The queue bar shows the queue itself while the agent is idle; the cards keep what the harness is holding.
  const cards = waitingOnly ? drawn.cards.filter((c) => c.waits !== "queue") : drawn.cards;
  const paused = drawn.paused && !waitingOnly;
  // A press the worker refuses leaves the card as it was: it frees again with the card's state, or after a while.
  useEffect(() => {
    setBusy(undefined);
  }, [waitingKey]);
  useEffect(() => {
    if (!busy) return;
    const timer = setTimeout(() => setBusy(undefined), 8000);
    return () => clearTimeout(timer);
  }, [busy]);
  if (!cards.length && !paused) return null;
  const act = async (card: chat.QueuedCard, action: "send_now" | "edit" | "remove") => {
    if (action === "edit") return setOpen(true);
    setBusy(card.id);
    // A waiting prompt's card stays pressed until the agent answers; a queue item's returns when the worker has.
    if (card.waits === "queue") {
      await store.queue("remove", topic, { id: card.id });
      setBusy(undefined);
    } else {
      const message = messages?.find((m) => m.id === card.id);
      if (!message || !store.press(action === "send_now" ? { text: "Send now", data: SEND_NOW } : { text: "Cancel", data: CANCEL_WAITING }, message)) setBusy(undefined);
    }
  };
  return (
    <>
      <ul className="queued" aria-label="Queued messages">
        {paused && (
          <li className="queued__card">
            <span className="queued__label">Queue paused</span>
            <span className="queued__text">A queued message was refused.</span>
            <span className="queued__actions">
              <button type="button" onClick={() => void store.queue("resume", topic)}>
                Resume
              </button>
            </span>
          </li>
        )}
        {(all ? cards : cards.slice(0, 3)).map((card) => (
          <li key={card.id} className="queued__card">
            <span className="queued__label">{card.sending ? "Sending" : card.waits === "queue" ? "Queued" : "Waiting"}</span>
            <span className="queued__text">{card.text}</span>
            {card.actions.length > 0 && (
              <span className="queued__actions">
                {card.actions.includes("send_now") && (
                  <button type="button" disabled={busy === card.id} title="Stop the agent's turn so this message goes now" onClick={() => void act(card, "send_now")}>
                    Send now
                  </button>
                )}
                {card.actions.includes("edit") && (
                  <button type="button" onClick={() => void act(card, "edit")}>
                    Edit
                  </button>
                )}
                {card.actions.includes("remove") && (
                  <button type="button" title={card.waits === "queue" ? undefined : "Takes it back; it is never sent"} aria-label={card.waits === "queue" ? "Remove queued message" : "Cancel this message"} data-testid={card.waits === "queue" ? undefined : "cancel-waiting"} disabled={busy === card.id} onClick={() => void act(card, "remove")}>
                    {card.waits === "queue" ? <X size={13} aria-hidden /> : "Cancel"}
                  </button>
                )}
              </span>
            )}
          </li>
        ))}
        {(cards.length > 3) && (
          <li className="queued__more">
            <button type="button" onClick={() => setAll(!all)}>
              {all ? "Show fewer" : `${cards.length - 3} more queued`}
            </button>
          </li>
        )}
      </ul>
      {open && <QueueDialog topic={topic} onClose={() => setOpen(false)} />}
    </>
  );
}

/** The chat's queue: drag to reorder, edit in place, remove, resume, or clear. */
export function QueueDialog({ topic, onClose }: { topic: string; onClose: () => void }) {
  const queue = useApp((s) => s.state.queues[topic]) as MessageQueue | undefined;
  const dropped = useApp((s) => s.state.droppedQueues[topic]) as QueueItem[] | undefined;
  const [editing, setEditing] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [dragging, setDragging] = useState<string | null>(null);
  /** The change waiting for Vendetta, as "<action>:<item>". */
  const [pending, setPending] = useState<string | null>(null);
  const change = async (action: string, fields: { id?: string; text?: string; index?: number } = {}) => {
    setPending(`${action}:${fields.id ?? ""}`);
    await store.queue(action, topic, fields);
    setPending(null);
  };
  const busy = (action: string, id = "") => pending === `${action}:${id}`;
  const items = queue?.items ?? [];
  return (
    <Dialog
      title="Queue"
      onClose={onClose}
      footer={
        items.length > 0 ? (
          <Button variant="danger" icon={<Trash2 size={15} />} onClick={() => change("clear")} busy={busy("clear")}>
            Clear queue
          </Button>
        ) : undefined
      }
    >
      {queue?.paused && (
        <div className="notice notice--warning">
          <p>A queued message was refused, so the queue stopped.</p>
          <Button size="sm" onClick={() => change("resume")} busy={busy("resume")}>
            Resume queue
          </Button>
        </div>
      )}
      {queue?.sending && <p className="muted small">A queued message is with the agent; the next waits for its turn to end.</p>}
      <p className="section-label">Sent in order, each after the agent’s turn ends</p>
      {items.length === 0 && <p className="muted">Nothing is waiting.</p>}
      <ol className="queue-list">
        {items.map((item, index) => (
          <li
            key={item.id}
            className={cx("queue-item", dragging === item.id && "is-dragging")}
            draggable={editing !== item.id}
            onDragStart={(e) => {
              setDragging(item.id);
              e.dataTransfer.effectAllowed = "move";
            }}
            onDragEnd={() => setDragging(null)}
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
              e.preventDefault();
              if (dragging && dragging !== item.id) change("move", { id: dragging, index });
              setDragging(null);
            }}
          >
            <GripVertical size={15} className="queue-item__grip" aria-hidden />
            {editing === item.id ? (
              <form
                className="queue-item__edit"
                onSubmit={(e) => {
                  e.preventDefault();
                  // The agent still gets the references for the names the edit keeps.
                  if (draft.trim()) change("edit", { id: item.id, text: queuedEdited(item.text, draft.trim()) });
                  setEditing(null);
                }}
              >
                <textarea value={draft} onChange={(e) => setDraft(e.target.value)} autoFocus rows={3} aria-label="Queued message" />
                <div className="row-actions">
                  <Button size="sm" onClick={() => setEditing(null)}>
                    Cancel
                  </Button>
                  <Button size="sm" variant="primary" type="submit">
                    Save
                  </Button>
                </div>
              </form>
            ) : (
              <>
                <span className="queue-item__text">{queuedShown(item.text)}</span>
                {busy("edit", item.id) && <Spinner size={13} label="Saving" />}
                <span className="row-actions">
                  <Button variant="ghost" size="sm" label="Move up" icon={<ChevronUp size={15} />} disabled={index === 0} onClick={() => change("move", { id: item.id, index: index - 1 })} />
                  <Button variant="ghost" size="sm" label="Move down" icon={<ChevronDown size={15} />} disabled={index === items.length - 1} onClick={() => change("move", { id: item.id, index: index + 1 })} />
                  <Button
                    variant="ghost"
                    size="sm"
                    label="Edit"
                    icon={<Pencil size={15} />}
                    onClick={() => {
                      setDraft(queuedShown(item.text));
                      setEditing(item.id);
                    }}
                  />
                  <Button variant="ghost" size="sm" label="Remove" icon={<Trash2 size={15} />} onClick={() => change("remove", { id: item.id })} busy={busy("remove", item.id)} />
                </span>
              </>
            )}
          </li>
        ))}
      </ol>
      {dropped && dropped.length > 0 && (
        <div className="notice">
          <p className="section-label">Lost when Vendetta restarted. These were never sent.</p>
          <ul className="dropped">
            {dropped.map((item) => (
              <li key={item.id}>{queuedShown(item.text)}</li>
            ))}
          </ul>
          <div className="row-actions">
            <Button size="sm" variant="primary" onClick={() => store.restoreDropped(topic, true)}>
              Queue them again
            </Button>
            <Button size="sm" variant="danger" onClick={() => store.restoreDropped(topic, false)}>
              Discard
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}

/** The response being read aloud: what it reads, where it is, and the controls. */
export function ListenBar() {
  const s = useApp((x) => x.version);
  void s;
  const speaker = store.speaker;
  const current = speaker.current;
  const [scrub, setScrub] = useState<number | null>(null);
  if (!current) return null;
  const progress = scrub ?? speaker.progress;
  return (
    <div className="listen" role="region" aria-label="Reading aloud">
      <div className="listen__head">
        <span className={cx("eq", (speaker.paused || speaker.loading) && "is-paused")} aria-hidden>
          <span />
          <span />
          <span />
        </span>
        <div className="listen__titles">
          <strong>{speaker.loading ? "Preparing the voice" : "Reading aloud"}</strong>
          <span>{current.text}</span>
        </div>
        <Button variant="ghost" size="sm" label="Stop" icon={<X size={16} />} onClick={() => speaker.stop()} />
      </div>
      {speaker.seekable && speaker.duration ? (
        <div className="listen__scrub">
          <input
            type="range"
            min={0}
            max={1000}
            value={Math.round(progress * 1000)}
            aria-label="Position"
            onChange={(e) => setScrub(Number(e.target.value) / 1000)}
            onPointerUp={() => {
              if (scrub !== null) speaker.seek(scrub);
              setScrub(null);
            }}
            onKeyUp={() => {
              if (scrub !== null) speaker.seek(scrub);
              setScrub(null);
            }}
          />
          <span className="num">{clock(progress * speaker.duration)}</span>
          <span className="num">-{clock(speaker.duration * (1 - progress))}</span>
        </div>
      ) : (
        <div className="listen__progress" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(progress * 100)}>
          <span className={cx(speaker.loading && "is-loading")} style={{ transform: `scaleX(${speaker.loading ? 1 : progress})` }} />
        </div>
      )}
      <div className="listen__controls">
        <Button variant="ghost" label={speaker.seekable ? "Back 15 seconds" : "From the start"} icon={speaker.seekable ? <RotateCcw size={18} /> : <SkipBack size={18} />} onClick={() => (speaker.seekable ? speaker.skip(-15) : speaker.replay())} />
        <Button variant="primary" className="listen__play" label={speaker.paused ? "Play" : "Pause"} icon={speaker.paused ? <Play size={18} /> : <Pause size={18} />} onClick={() => speaker.togglePause()} disabled={speaker.loading} />
        <Button variant="ghost" label="Forward 15 seconds" icon={<RotateCw size={18} />} onClick={() => speaker.skip(15)} disabled={!speaker.seekable} />
        <button type="button" className="rate num" onClick={() => speaker.cycleRate()} aria-label={`Speed ${speaker.rate} times`}>
          {speaker.rate}×
        </button>
      </div>
    </div>
  );
}

export { Speaker };
