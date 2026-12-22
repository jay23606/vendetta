// The card at a chat's foot. On its top edge, whenever the agent isn't simply ready, what it is at: a tap opens its
// plan, what waits to be sent and its subagents. Beneath it the newest message still waiting, then the message box.
import { ChevronUp, ListChecks, ListOrdered, Pause, SquareTerminal } from "lucide-react";
import { type ReactNode, useEffect, useMemo, useState } from "react";
import * as chat from "../../kit/chatState";
import { type Topic, subagentsLabel, toolText } from "../../kit/models";
import { count } from "../../kit/teams";
import type { Progress } from "../../kit/wire";
import { readLocal, writeLocal } from "../../model/storage";
import { store, useApp } from "../../model/store";
import { QueueDialog, queueSummary } from "../Bars";
import { Button, StateGlyph, cx } from "../common";
import { CANCEL_WAITING, SEND_NOW } from "../MessageRow";
import { ProgressList } from "../Progress";
import { StartCard } from "../Start";
import { SubagentList } from "../Subagents";
import { Since, useStrip } from "./strip";

type Action = chat.QueuedCard["actions"][number];

/** What the chat's agent has not read yet, oldest first, as the kit lists it, and what each message can still do. */
function useWaiting(topic: string, running: boolean) {
  const queue = useApp((s) => s.state.queues[topic]);
  const messages = useApp((s) => s.state.messages[chat.key(topic)]);
  // The array changes in place; what the cards read of it is each owner message's receipt.
  const waitingKey = useApp((s) => (s.state.messages[chat.key(topic)] ?? []).map((m) => (m.from === "owner" ? `${m.id}${m.receipt ?? ""}${m.cancellable ? "c" : ""}${m.text}` : "")).join("|"));
  const deliversNow = useApp((s) => {
    if (s.link.kind !== "online") return false;
    const provider = s.state.topics[topic]?.provider ?? s.history?.find((e) => e.topic === topic)?.provider;
    return !!provider && !!s.harnesses.find((h) => h.id === provider)?.capabilities.includes("delivers_now");
  });
  const [ordering, setOrdering] = useState(false);
  const [busy, setBusy] = useState<string>();
  const { cards, paused } = useMemo(() => chat.queued(store.state, topic, running, deliversNow), [topic, queue, waitingKey, running, deliversNow]);
  // A press the worker refuses leaves the card as it was: it frees again with the card's state, or after a while.
  useEffect(() => {
    setBusy(undefined);
  }, [waitingKey]);
  useEffect(() => {
    if (!busy) return;
    const timer = setTimeout(() => setBusy(undefined), 8000);
    return () => clearTimeout(timer);
  }, [busy]);
  const act = async (card: chat.QueuedCard, action: Action) => {
    if (action === "edit") return setOrdering(true);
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
  return { cards, paused, busy, act, ordering, setOrdering };
}

type Waiting = ReturnType<typeof useWaiting>;

/** Messages the agent has not read yet, and what each can still do. `headed`: the list stands under its own "Queued". */
function QueuedMessages({ cards, busy, act, headed = false }: Pick<Waiting, "cards" | "busy" | "act"> & { headed?: boolean }) {
  return (
    <ul className="queued" aria-label="Queued messages">
      {cards.map((card) => (
        <li key={card.id} className="queued__card">
          {(card.sending || !headed) && <span className="queued__label">{card.sending ? "Sending" : "Queued"}</span>}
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
                <button type="button" title={card.waits === "queue" ? "Remove it from the queue" : "Takes it back; it is never sent"} aria-label={card.waits === "queue" ? "Remove queued message" : "Cancel this message"} data-testid={card.waits === "queue" ? undefined : "cancel-waiting"} disabled={busy === card.id} onClick={() => void act(card, "remove")}>
                  {card.waits === "queue" ? "Remove" : "Cancel"}
                </button>
              )}
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}

function Group({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="details__group" aria-label={title}>
      <h3 className="details__title">
        {title}
        {action}
      </h3>
      {children}
    </section>
  );
}

/** What the strip opens: the plan, the messages waiting, the subagents. */
function Details({ topic, info, progress, waiting, lost }: { topic: string; info: Topic; progress?: Progress; waiting: Waiting; lost: number }) {
  const { cards, paused } = waiting;
  return (
    <div className="details">
      {progress && (
        <Group title="Plan">
          <ProgressList progress={progress} topic={topic} replyable={() => true} />
        </Group>
      )}
      {(cards.length > 0 || paused || lost > 0) && (
        <Group
          title="Queued"
          action={
            (cards.some((c) => c.waits === "queue") || lost > 0) && (
              <button type="button" className="details__action" onClick={() => waiting.setOrdering(true)}>
                {lost > 0 && !cards.length ? "Restore…" : "Reorder or clear…"}
              </button>
            )
          }
        >
          {paused && (
            <p className="details__paused">
              A queued message was refused, so the queue stopped.
              <Button size="sm" onClick={() => void store.queue("resume", topic)}>
                Resume
              </Button>
            </p>
          )}
          {cards.length > 0 && <QueuedMessages {...waiting} headed />}
        </Group>
      )}
      {!!info.subagents?.length && (
        <Group title="Subagents">
          <SubagentList subagents={info.subagents} />
        </Group>
      )}
    </div>
  );
}

/** The strip on the card's top edge, and what is still to be sent beneath it. */
function Strip({ topic, info }: { topic: string; info: Topic }) {
  const running = info.state === "running";
  // A new agent's start says itself on its own card.
  const at = useStrip(topic, true);
  const said = info.start ? null : at;
  const progress = useApp((s) => s.state.progress[topic]);
  const queue = useApp((s) => s.state.queues[topic]);
  const lost = useApp((s) => s.state.droppedQueues[topic]?.length ?? 0);
  const all = useWaiting(topic, running);
  // The message an agent starts with stands in the chat already; only what waits behind it is queued.
  const waiting = info.start ? { ...all, cards: all.cards.filter((c) => c.waits === "queue") } : all;
  const [open, setOpen] = useState<boolean>(() => readLocal("progressExpanded", false));
  // The plan as one line, as the kit counts it.
  const plan = useMemo(() => (progress ? chat.planBar(store.state, topic) : undefined), [topic, progress]);
  const { cards, paused } = waiting;
  const helpers = info.subagents?.length ?? 0;
  const held = paused || lost > 0;
  // One message waiting shows as itself, beneath the strip.
  const queued = held || (!running && queue && !cards.length) ? queueSummary(queue, lost) : cards.length > 1 ? `${cards.length} queued` : undefined;
  // One thing in words, the first that holds; the rest as figures at its right.
  const says: { kind: "state" | "queue" | "plan" | "helpers"; icon: ReactNode; text: string } | undefined = said
    ? { kind: "state", icon: <StateGlyph state={said.state} size={14} />, text: said.text }
    : held
      ? { kind: "queue", icon: <Pause size={14} />, text: queued! }
      : plan
        ? { kind: "plan", icon: <ListChecks size={14} />, text: plan.step ?? "Plan finished" }
        : helpers
          ? { kind: "helpers", icon: <StateGlyph state="running" size={14} />, text: subagentsLabel(helpers) }
          : queued
            ? { kind: "queue", icon: <ListOrdered size={14} />, text: queued }
            : undefined;
  const opens = !!progress || cards.length > 0 || held || helpers > 0;
  const shown = open && opens;
  const newest = cards.at(-1);
  if (!says && !newest) return null;
  const line = says && (
    <>
      <span className="strip__icon">{says.icon}</span>
      <span className="strip__text" title={says.text}>
        {says.text}
      </span>
      {said?.sinceMs !== undefined && <Since ms={said.sinceMs} className="strip__since" />}
      <span className="strip__facts">
        {helpers > 0 && says.kind !== "helpers" && <span>{count(helpers, "subagent")}</span>}
        {queued && says.kind !== "queue" && <span className={cx(held && "tone-ask")}>{queued}</span>}
        {plan?.blocked && <span className="strip__blocked">{progress?.summary.blocked ?? 1} blocked</span>}
        {plan && (
          <span className="strip__count num" role="img" aria-label={`${plan.done} of ${plan.total} done`}>
            {plan.done}/{plan.total}
          </span>
        )}
        {opens && <ChevronUp size={14} className={cx("strip__chevron", shown && "is-open")} aria-hidden />}
      </span>
    </>
  );
  const subject = progress ? "Progress" : "details";
  return (
    <>
      {shown && <Details topic={topic} info={info} progress={progress} waiting={waiting} lost={lost} />}
      {says &&
        (opens ? (
          <button
            type="button"
            className={cx("strip", says.kind === "queue" && held && "is-held")}
            aria-expanded={shown}
            aria-label={`${shown ? "Hide" : "Show"} ${subject}: ${says.text}`}
            onClick={() => {
              setOpen(!shown);
              writeLocal("progressExpanded", !shown);
            }}
          >
            {line}
          </button>
        ) : (
          <div className="strip" role="status">
            {line}
          </div>
        ))}
      {newest && !shown && <QueuedMessages {...waiting} cards={[newest]} />}
      {waiting.ordering && <QueueDialog topic={topic} onClose={() => waiting.setOrdering(false)} />}
    </>
  );
}

/** An approval no card in the chat can answer: the call that waits, and the terminal that takes the answer. */
function TerminalAnswer({ topic, info }: { topic: string; info: Topic }) {
  const call = (info.tools ?? []).filter((t) => !t.done).at(-1);
  return (
    <div className="box__approval" role="alert">
      {call && <code>{toolText(call)}</code>}
      <p>Answer it in the agent’s terminal.</p>
      <Button size="sm" icon={<SquareTerminal size={14} />} onClick={() => store.inspect(topic)}>
        Open terminal
      </Button>
    </div>
  );
}

export function MessageBox({ topic, info, away, answerable, children }: { topic?: string; info?: Topic; away: boolean; /** A card in the chat takes the approval it waits for. */ answerable: boolean; /** The message box, or why there is none. */ children: ReactNode }) {
  return (
    <div className="box">
      {topic && info?.start && <StartCard topic={topic} start={info.start} />}
      {topic && info && <Strip key={topic} topic={topic} info={info} />}
      {topic && info?.state === "approval" && !away && !answerable && <TerminalAnswer topic={topic} info={info} />}
      {children}
    </div>
  );
}
