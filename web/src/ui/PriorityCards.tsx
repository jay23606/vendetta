// Command mode's priority cards: every open question and approval the feed
// covers, pinned atop the Master's column until answered.
import { ChevronRight, X } from "lucide-react";
import { useMemo } from "react";
import * as chat from "../kit/chatState";
import { type PriorityCard, priorityCards } from "../model/priority";
import { store, useApp } from "../model/store";
import { Button, PlaceLine, SectionLabel, StateGlyph, usePlace } from "./common";

/** The cards, newest first. */
export function usePriorityCards(): PriorityCard[] {
  const state = useApp((s) => s.state);
  return useMemo(() => priorityCards(state), [state]);
}

export function PriorityCards() {
  const cards = usePriorityCards();
  const approvals = cards.filter((c) => c.kind === "approval").length;
  const onCall = useApp((s) => !!s.commandLine);
  // Set aside for the call, as iOS's Back to call: they show again when a new one comes.
  const aside = useApp((s) => !!s.commandLine && s.commandLine.shownCard === undefined);
  if (!cards.length || aside) return null;
  return (
    <section className="priority" aria-label="Needs you">
      <SectionLabel
        title={
          <>
            Needs you <span className="num">{cards.length}</span>
          </>
        }
      >
        {onCall && (
          <Button size="sm" variant="ghost" onClick={() => store.commandLine?.setAside()}>
            Back to call
          </Button>
        )}
      </SectionLabel>
      {cards.map((card) => (
        <Card key={card.message} card={card} keys={approvals === 1 && card.kind === "approval"} />
      ))}
    </section>
  );
}

function Card({ card, keys }: { card: PriorityCard; keys: boolean }) {
  const pending = useApp((s) => (s.commandLine?.pending?.card.message === card.message ? s.commandLine.pending : undefined));
  const open = useApp((s) => s.command?.lookingAt?.topic === card.topic);
  const title = useApp((s) => chat.displayName(s.state, card.topic));
  const info = useApp((s) => s.state.topics[card.topic]);
  const place = usePlace(info);
  const approval = card.kind === "approval";
  const message = () => chat.find(store.state, card.topic, card.message);
  const look = () => store.lookAt(open ? undefined : { topic: card.topic, hash: store.hashOfTopic(card.topic) });
  return (
    <article className="card priority-card" data-testid="priority-card" aria-label={`${title} ${approval ? "needs approval" : "asks"}`}>
      <header className="priority-card__head">
        <StateGlyph state={approval ? "approval" : "question"} size={16} />
        <span className="card__title">{title}</span>
        <Button size="sm" variant="ghost" className="priority-card__open" pressed={open} onClick={look}>
          {open ? "Close" : "Open"} <ChevronRight size={14} aria-hidden />
        </Button>
        <PlaceLine parts={place} provider={info?.provider} className="priority-card__place" />
      </header>
      <p className="priority-card__text">{approval ? (card.code ? `Wants to run ${card.tool}` : card.text) : card.text}</p>
      {approval && card.code && <code className="card__code priority-card__code">{card.code}</code>}
      {pending ? (
        <div className="priority-card__pending" role="status">
          <span className="priority-card__countdown">
            {pending.allow ? "Allowing" : "Denying"}
            {pending.reading ? "…" : ` in ${Math.ceil(pending.left / 1000)} s`}
          </span>
          <span className="priority-card__bar" aria-hidden>
            <span style={{ transform: `scaleX(${pending.reading ? 1 : pending.left / Math.max(1, pending.total)})` }} />
          </span>
          <Button size="sm" variant="secondary" icon={<X size={13} />} onClick={() => store.commandLine?.cancel()}>
            Cancel
          </Button>
        </div>
      ) : (
        <div className="priority-card__actions">
          {approval ? (
            <>
              {card.allow && (
                <Button size="sm" variant="primary" onClick={() => store.commandLine?.answer(card, true)}>
                  {card.allow.text} {keys && <kbd className="key-hint">A</kbd>}
                </Button>
              )}
              {card.deny && (
                <Button size="sm" variant="secondary" onClick={() => store.commandLine?.answer(card, false)}>
                  {card.deny.text} {keys && <kbd className="key-hint">D</kbd>}
                </Button>
              )}
              <span className="priority-card__hint">or say allow or deny</span>
            </>
          ) : (
            <>
              {card.options.map((option, i) => (
                <Button
                  key={option.data}
                  size="sm"
                  variant={i === 0 ? "primary" : "secondary"}
                  onClick={() => {
                    const m = message();
                    if (m) store.press(option, m);
                  }}
                >
                  {option.text}
                </Button>
              ))}
              <span className="priority-card__hint">or say what to tell it</span>
            </>
          )}
        </div>
      )}
    </article>
  );
}

