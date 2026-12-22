// A chat that waits on the owner, as a card wherever it is answered away from its chat: Home and command mode.
import type { ReactNode } from "react";
import * as chat from "../kit/chatState";
import type { AgentState } from "../kit/models";
import { useApp } from "../model/store";
import { ChatPicture, PlaceLine, StateGlyph, usePlace } from "./common";

/** The list's row opened up: its state, its title, what it asks and where it runs, then the command it wants to run and the answers. */
export function AskCard({ topic, state, says, code, href, end, children, ...rest }: {
  topic: string;
  state: AgentState;
  says?: string;
  code?: string;
  /** Makes the title a link. */
  href?: string;
  /** What stands at the title's end: a time, or a button. */
  end?: ReactNode;
  children?: ReactNode;
  "data-testid"?: string;
}) {
  const info = useApp((s) => s.state.topics[topic]);
  const title = useApp((s) => chat.displayName(s.state, topic));
  const place = usePlace(info);
  const label = state === "approval" ? `${title} needs approval` : state === "question" ? `${title} asks` : title;
  return (
    <article className="card ask-card" aria-label={label} data-testid={rest["data-testid"]}>
      <StateGlyph state={state} size={16} />
      <div className="ask-card__body">
        <header className="ask-card__line">
          <ChatPicture avatar={info?.avatar} />
          {href ? (
            <a className="card__title" href={href}>
              {title}
            </a>
          ) : (
            <span className="card__title">{title}</span>
          )}
          {end && <span className="card__end">{end}</span>}
        </header>
        {says && <p className="ask-card__says">{says}</p>}
        <PlaceLine parts={place} provider={info?.provider} className="ask-card__place" />
        {code && <code className="card__code">{code}</code>}
        {children}
      </div>
    </article>
  );
}

/** What an approval wants, in a line above its command. */
export const approvalSays = (card: { text: string; code?: string; tool?: string }): string => (card.code && card.tool ? `Wants to run ${card.tool}` : card.text);
