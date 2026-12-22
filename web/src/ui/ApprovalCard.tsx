import { ChevronDown, ChevronUp, CircleCheck, CircleMinus, CircleX, File, Info } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import type { ApprovalCard as Card, DiffLine } from "../kit/approval";
import type { Message } from "../kit/models";
import { store } from "../model/store";
import { useAnswerGuard } from "./answerGuard";
import { Button, QuietLine, StateGlyph, cx } from "./common";
import { ToolIcon } from "./Markdown";

/** The first line of a card that waits for the owner's word: the approval's sign, and what is of note at its end. */
export function ApprovalHead({ children }: { children?: ReactNode }) {
  return (
    <header className="ask-head tone-alarm">
      <StateGlyph state="approval" />
      <span className="ask-head__words">Needs your approval</span>
      <span className="ask-head__end">{children}</span>
    </header>
  );
}

/**
 * A provider's permission dialog as a card: what the call is for and its tool,
 * its command or edit folded to a few lines, why the provider asks, and the
 * dialog's own buttons. Once answered it is one quiet line saying how it
 * ended, which opens on a click; one that can no longer be answered from here
 * says how it still can be, or why not.
 * `buttons`: whether its buttons show (`showsButtons`); in another person's chat they stay the sharer's.
 */
export function ApprovalCard({ card, message, buttons: shown }: { card: Card; message: Message; buttons: boolean }) {
  const [opened, setOpened] = useState(false);
  const [pressed, setPressed] = useState<string | null>(null);
  useEffect(() => setPressed(null), [message.buttons]);
  const full = card.open || opened;
  const answerable = card.open && shown;
  const [held, answers] = useAnswerGuard(answerable ? message.id : undefined);
  const buttons = message.buttons.flat();
  const primary = buttons.find((b) => b.role !== "cancel");
  return (
    <section className={cx("approval-card", card.open ? "chat-card" : "is-settled", full && "is-full")} data-testid={card.open ? "approval-card" : "approval-settled"} aria-label={card.open ? `Approval needed: ${card.tool}` : `${card.outcome}: ${card.tool}`}>
      {card.open ? (
        <ApprovalHead>
          <ToolIcon name={card.tool} />
          {card.tool}
        </ApprovalHead>
      ) : (
        <QuietLine className="approval-card__line" mark={<Outcome outcome={card.outcome} />} lead={card.outcome} open={opened} onToggle={() => setOpened((o) => !o)}>
          <span className="quiet-line__what">{opened ? card.tool : `${card.tool} · ${card.title}`}</span>
        </QuietLine>
      )}
      {full && (
        <div className={cx("approval-card__body", !card.open && "chat-card")}>
          <h3 className="approval-card__title">{card.title}</h3>
          {card.path && card.path !== card.title && (
            <div className="approval-card__path" title={card.path}>
              <File size={12} aria-hidden />
              <span>{card.path}</span>
            </div>
          )}
          {card.code && <Code code={card.code} folded={card.code_folded} />}
          {card.diff.length > 0 && <Diff lines={card.diff} folded={card.diff_folded} />}
          {card.reason && <p className="approval-card__reason">{card.reason}</p>}
          {answerable && buttons.length > 0 && (
            <div ref={answers} className="chat-card__actions">
              {buttons.map((button) => (
                <Button
                  key={button.data}
                  variant={button === primary ? (button.role === "destructive" ? "danger" : "primary") : "secondary"}
                  disabled={pressed !== null}
                  busy={pressed === button.data}
                  held={held}
                  onClick={() => {
                    setPressed(button.data);
                    store.press(button, message);
                  }}
                >
                  {button.text}
                </Button>
              ))}
            </div>
          )}
        </div>
      )}
      {card.note && <AnswerableNote note={card.note} />}
    </section>
  );
}

/** How a card that lost its buttons can still be answered, or why not. */
export function AnswerableNote({ note }: { note: string }) {
  return (
    <p className="answerable-note" data-testid="answerable-note">
      <Info size={13} aria-hidden />
      <span>{note}</span>
    </p>
  );
}

function Outcome({ outcome }: { outcome: string | null }) {
  if (outcome?.startsWith("Allowed")) return <CircleCheck size={14} className="quiet-line__mark is-allowed" aria-hidden />;
  if (outcome === "Denied") return <CircleX size={14} className="quiet-line__mark is-denied" aria-hidden />;
  return <CircleMinus size={14} className="quiet-line__mark" aria-hidden />;
}

function lineCount(text: string) {
  return text.split("\n").length;
}

/** Shows what a long command or edit keeps folded, saying how much that is. */
function Fold({ open, hidden, onToggle }: { open: boolean; hidden: number; onToggle: () => void }) {
  return (
    <button type="button" className="approval-card__fold" aria-expanded={open} onClick={onToggle}>
      {open ? <ChevronUp size={13} aria-hidden /> : <ChevronDown size={13} aria-hidden />}
      {open ? "Show less" : `Show ${hidden} more lines`}
    </button>
  );
}

function Code({ code, folded }: { code: string; folded: string | null }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="approval-card__code">
      <pre data-testid="approval-code">{open || folded === null ? code : folded}</pre>
      {folded !== null && <Fold open={open} hidden={lineCount(code) - lineCount(folded)} onToggle={() => setOpen((o) => !o)} />}
    </div>
  );
}

function Diff({ lines, folded }: { lines: DiffLine[]; folded: number }) {
  const [open, setOpen] = useState(false);
  const shown = open ? lines : lines.slice(0, folded);
  return (
    <div className="approval-card__code approval-card__diff" data-testid="approval-diff">
      <pre>
        {shown.map((line, i) => (
          <span key={i} className={cx("approval-card__diff-line", line.sign === "+" ? "is-added" : line.sign === "-" ? "is-removed" : "is-kept")}>
            <span className="approval-card__sign" aria-label={line.sign === "+" ? "added" : line.sign === "-" ? "removed" : undefined}>
              {line.sign}
            </span>
            {line.text || " "}
            {"\n"}
          </span>
        ))}
      </pre>
      {lines.length > folded && <Fold open={open} hidden={lines.length - folded} onToggle={() => setOpen((o) => !o)} />}
    </div>
  );
}
