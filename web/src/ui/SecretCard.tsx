import { ChevronDown, ChevronUp, CircleCheck, CircleMinus, CircleX, Clock, KeyRound } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Choice, Message } from "../kit/models";
import { isolated, type SecretCardWords, secretWords, timeLeft } from "../kit/secrets";
import type * as Wire from "../kit/wire";
import { store } from "../model/store";
import { Button, type Confirmation, ConfirmDialog, cx } from "./common";
import { useNow } from "./plugin/motion";

/** A press the server answers only with a toast must not lock the card. */
const PRESS_HOLD_MS = 8000;

/**
 * An agent's request for a secret (docs/app-protocol.md, "Secret requests"), as
 * the iOS app draws it: who asks for what, the agent's own words and command
 * marked as its own, a save's vault picker, and the default way to allow beside
 * Deny with the other ways under them. A save's vault is picked here and goes
 * with the choice pressed. Once decided it folds to one line saying how it
 * ended, which opens on a click. It never shows a value: the request holds
 * none. Only buttons the message still holds can be pressed, and Always, which
 * outlives the request, asks first. Its words are the kit's, under one text rule
 * for secret cards, and the agent's title is quoted, so none reads as the app's.
 */
export function SecretCard({ card, message }: { card: Wire.SecretCard; message: Message }) {
  const open = !card.decision;
  const [opened, setOpened] = useState(false);
  const [pressed, setPressed] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<Confirmation>();
  /** The vault a save goes to, as the owner sees it picked: the agent's until they pick another. */
  const [vault, setVault] = useState(card.save?.vault);
  useEffect(() => setVault(card.save?.vault), [card.request, card.save?.vault]);
  const held = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => {
    setPressed(null);
    clearTimeout(held.current);
  }, [card, message.buttons]);
  useEffect(() => () => clearTimeout(held.current), []);
  const button = (data: string): Choice | undefined => message.buttons.flat().find((b) => b.data === data);
  /** An ask's typed value: in this card's state alone, cleared once sent or settled. */
  const [typed, setTyped] = useState("");
  useEffect(() => {
    if (!open) setTyped("");
  }, [open]);
  /** A choice on a save carries the vault picked, an ask's its typed value; Deny carries neither. */
  const press = (choice: Choice, picked?: string, value?: string) => {
    setPressed(choice.data);
    if (!store.press(choice, message, picked, undefined, value)) return setPressed(null);
    if (value !== undefined) setTyped("");
    clearTimeout(held.current);
    held.current = setTimeout(() => setPressed((p) => (p === choice.data ? null : p)), PRESS_HOLD_MS);
  };
  const words = secretWords(card);
  const name = words.agent;
  const what = words.what;
  /** Always makes an allow entry for the item and the project: it asks first, as the chooser does. */
  const choose = (choice: Choice, scope: Wire.SecretScope) => {
    if (card.ask) return typed ? press(choice, undefined, typed) : undefined;
    const go = () => press(choice, card.save ? vault : undefined);
    if (scope !== "always") return go();
    setConfirm({ title: words.always_title, message: words.always_message, confirm: "Always allow", onConfirm: go });
  };
  const outcome = words.outcome ?? "";
  return (
    <section
      className={cx("approval-card approval-card--alone secret-card", !open && "is-settled", (open || opened) && "is-full")}
      data-testid={open ? "secret-card" : "secret-settled"}
      aria-label={open ? `Agent ${name} ${words.verb} ${what}` : `${outcome}: agent ${name}, ${what}`}
    >
      {open ? (
        <Header card={card} words={words} />
      ) : (
        <button type="button" className="approval-card__line" aria-expanded={opened} onClick={() => setOpened((o) => !o)}>
          <Outcome state={card.decision!.state} />
          <span className="approval-card__outcome">{outcome}</span>
          <KeyRound size={14} className="approval-card__line-icon" aria-hidden />
          <span className="approval-card__summary">
            {opened ? (
              words.provider
            ) : (
              <>
                <bdi className="agent-text">{name}</bdi> · <bdi className="agent-text">{what}</bdi>
              </>
            )}
          </span>
          {opened ? <ChevronUp size={14} aria-hidden className="approval-card__chevron" /> : <ChevronDown size={14} aria-hidden className="approval-card__chevron" />}
        </button>
      )}
      {(open || opened) && (
        <div className="approval-card__body">
          <p className="secret-card__headline" data-testid="secret-title">
            <span className="secret-card__muted">Agent </span>
            <strong>
              <bdi className="agent-text">{name}</bdi>
            </strong>{" "}
            {words.verb}{" "}
            <strong>
              <bdi className="agent-text">{what}</bdi>
            </strong>
          </p>
          <Details words={words} />
          {card.confirm && <Changes changes={words.changes} />}
          {card.ask && open && <AskField label={words.ask_label ?? ""} value={typed} busy={pressed !== null} onChange={setTyped} onSend={() => {
            const send = card.choices[0] && button(card.choices[0].data);
            if (send && typed) press(send, undefined, typed);
          }} />}
          {card.save && <SaveTo save={card.save} names={words.vaults} decided={words.decided_vault} open={open} picked={vault} busy={pressed !== null} onPick={setVault} />}
          {words.words_label && (
            <div className="secret-card__words">
              <span className="secret-card__kicker">{words.words_label}</span>
              {words.reason !== null && (
                <p className="secret-card__reason agent-text" dir="auto" data-testid="secret-reason">
                  {words.reason}
                </p>
              )}
              {words.command !== null && (
                <div className="approval-card__code">
                  <pre className="agent-text" dir="auto" data-testid="secret-command">
                    {words.command}
                  </pre>
                </div>
              )}
            </div>
          )}
          {open && <Actions card={card} pressed={pressed} needsValue={!!card.ask && !typed} button={button} onChoose={choose} onDeny={(deny) => press(deny)} />}
        </div>
      )}
      {confirm && <ConfirmDialog confirmation={confirm} onClose={() => setConfirm(undefined)} />}
    </section>
  );
}

function Header({ card, words }: { card: Wire.SecretCard; words: SecretCardWords }) {
  const now = useNow();
  return (
    <div className="approval-card__head">
      <KeyRound size={14} className="approval-card__icon" aria-hidden />
      <span className="approval-card__tool">{words.provider}</span>
      <span className="approval-card__dot" aria-hidden>
        ·
      </span>
      <span className="approval-card__ask">Needs approval</span>
      <span className="secret-card__left num" data-testid="secret-left">
        {timeLeft(card.expires_ms, now)}
      </span>
    </div>
  );
}

/** Who asks, then what: one item's field, vault, and manager, each of several on its own line, what a save writes, or the page an ask goes to. */
function Details({ words }: { words: SecretCardWords }) {
  const items = words.items;
  return (
    <div className="secret-card__details">
      {words.requester && <span>{words.requester}</span>}
      {words.origin && <span data-testid="secret-origin">{words.origin}</span>}
      {items.length === 1 ? (
        <span>{items[0].words}</span>
      ) : (
        items.map((item, i) => (
          <span key={i}>
            <span className="secret-card__item">{item.title}</span>
            {"  "}
            {item.words}
          </span>
        ))
      )}
      {words.save && <span>{words.save}</span>}
    </div>
  );
}

/** Where a save goes: while open, a chip per vault it may go to, the picked one filled, as on iOS; the pick goes with the choice pressed. */
function SaveTo({ save, names, decided, open, picked, busy, onPick }: { save: Wire.SecretSave; names: { id: string; name: string }[]; decided: string | null; open: boolean; picked?: string; busy: boolean; onPick: (vault: string) => void }) {
  const current = decided ?? names.find((v) => v.id === (picked ?? save.vault))?.name ?? isolated(picked ?? save.vault);
  return (
    <div className="secret-card__save">
      <span className="secret-card__save-label">Save to</span>
      {open && save.vaults.length > 1 ? (
        <span className="secret-card__vaults" role="radiogroup" aria-label="Save to">
          {save.vaults.map((v) => {
            const on = v.id === picked;
            return (
              <button key={v.id} type="button" role="radio" aria-checked={on} className={cx("secret-card__vault-chip", on && "is-on")} disabled={busy} onClick={() => onPick(v.id)} data-testid={`secret-vault-${v.id}`}>
                {names.find((n) => n.id === v.id)?.name ?? isolated(v.name)}
              </button>
            );
          })}
        </span>
      ) : (
        <span className="secret-card__vault" data-testid="secret-vault-fixed">
          {current}
        </span>
      )}
    </div>
  );
}

/** What confirming applies, a line each, in the server's words. */
function Changes({ changes }: { changes: SecretCardWords["changes"] }) {
  return (
    <ul className="secret-card__changes" data-testid="secret-changes">
      {changes.map((change, i) => (
        <li key={i}>
          <span className="secret-card__item">{change.title}</span> <span className="secret-card__change-detail">{change.detail}</span>
        </li>
      ))}
    </ul>
  );
}

/**
 * An ask's masked field: what the owner types goes with Send alone. No
 * autocomplete or password manager offer, never saved, cleared once sent.
 */
function AskField({ label, value, busy, onChange, onSend }: { label: string; value: string; busy: boolean; onChange: (value: string) => void; onSend: () => void }) {
  return (
    <form
      className="secret-card__ask"
      onSubmit={(event) => {
        event.preventDefault();
        onSend();
      }}
    >
      <input
        type="password"
        className="secret-card__ask-input"
        aria-label={`Value for ${label}`}
        placeholder="Type it here"
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        data-1p-ignore
        data-lpignore="true"
        data-form-type="other"
        maxLength={16384}
        disabled={busy}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        data-testid="secret-ask-input"
      />
      <span className="secret-card__ask-note">Goes to the agent's command alone; the agent never sees it.</span>
    </form>
  );
}

/** The default way to allow beside Deny; the other ways under them. */
function Actions({ card, pressed, needsValue, button, onChoose, onDeny }: { card: Wire.SecretCard; pressed: string | null; needsValue: boolean; button: (data: string) => Choice | undefined; onChoose: (choice: Choice, scope: Wire.SecretScope) => void; onDeny: (deny: Choice) => void }) {
  const choices = card.choices.flatMap((c) => {
    const held = button(c.data);
    return held ? [{ choice: c, button: held }] : [];
  });
  const deny = button(card.deny);
  if (!choices.length && !deny) return null;
  const [first, ...rest] = choices;
  return (
    <div className="secret-card__actions" role="group" aria-label="Answer">
      <div className="secret-card__row">
        {first && (
          <Button variant="primary" disabled={pressed !== null || needsValue} busy={pressed === first.button.data} onClick={() => onChoose(first.button, first.choice.scope)} className="secret-card__main">
            {first.choice.label}
          </Button>
        )}
        {deny && (
          <Button variant="secondary" disabled={pressed !== null} busy={pressed === deny.data} onClick={() => onDeny(deny)} className="secret-card__main">
            {deny.text}
          </Button>
        )}
      </div>
      {rest.length > 0 && (
        <div className="secret-card__row secret-card__row--more">
          {rest.map((o) => (
            <Button key={o.choice.data} size="sm" disabled={pressed !== null} busy={pressed === o.button.data} onClick={() => onChoose(o.button, o.choice.scope)}>
              {o.choice.label}
            </Button>
          ))}
        </div>
      )}
    </div>
  );
}

function Outcome({ state }: { state: Wire.SecretState }) {
  if (state === "allowed") return <CircleCheck size={15} className="approval-card__mark is-allowed" aria-hidden />;
  if (state === "denied") return <CircleX size={15} className="approval-card__mark is-denied" aria-hidden />;
  if (state === "expired") return <Clock size={15} className="approval-card__mark" aria-hidden />;
  return <CircleMinus size={15} className="approval-card__mark" aria-hidden />;
}
