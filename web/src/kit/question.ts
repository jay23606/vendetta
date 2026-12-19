// Native views of the router's question menus, as the server describes them.
import type { Choice, Message } from "./models";
import { questionKeyAnswer, questionOptions, questionShowsButtons } from "./rust";
import type * as Wire from "./wire";

export interface QuestionOption {
  number: number;
  label: string;
  detail?: string;
  recommended: boolean;
  selected: boolean;
  button: Choice;
}

export interface QuestionCard {
  step?: number;
  steps?: number;
  review: boolean;
  prompt: string;
  multi: boolean;
  freeform: boolean;
  options: QuestionOption[];
  /** Custom, note, done, back, submit, and cancel, in the router's order. */
  actions: Choice[];
  extras: string[];
  /** Choosing an option submits immediately (single question, single choice). */
  submitsOnPick: boolean;
}

/** A question message's card; undefined when it has none or its buttons are gone. */
export function questionCard(message: Message): QuestionCard | undefined {
  const card = message.question;
  if (!card || !message.buttons.length) return undefined;
  return {
    step: card.step,
    steps: card.steps,
    review: card.review,
    prompt: card.prompt,
    multi: card.multi,
    freeform: card.freeform,
    options: card.options.map((option) => ({
      number: option.number,
      label: option.label,
      detail: option.detail,
      recommended: option.recommended,
      selected: option.selected,
      button: { text: String(option.number), data: option.data },
    })),
    actions: card.actions,
    extras: card.extras,
    submitsOnPick: card.submits_on_pick,
  };
}

/**
 * Whether a question's or approval's buttons show: it has some, its agent
 * takes an answer from here now, and this person may give it. In another
 * person's chat (`shared`) questions are answered while the sharer answers;
 * approvals stay the sharer's.
 */
export function showsButtons(message: Pick<Message, "buttons" | "question" | "approval">, shared: Wire.SharedFrom | undefined): boolean {
  const approval = !!message.approval;
  const answerable = approval ? message.approval?.answerable : message.question?.answerable;
  return questionShowsButtons(message.buttons.length > 0, answerable ? JSON.stringify(answerable) : undefined, shared ? shared.state === "linked" : undefined, approval);
}

/** A question menu that takes no more answers: its card stays, without buttons. */
export function isResolvedMenu(message: Message): boolean {
  return !!message.question && (message.question.resolved === true || message.buttons.length === 0);
}

/** A page of a resolved question as it was last shown, with the owner's replies while it showed. */
export type AskedPage = NonNullable<Message["questionAsked"]>[number];

/** A resolved menu's questions and titles, as the kit chose them for its thread (crates/kit/src/asked.rs); a lone menu, its own card and the kit's title for it. */
export function askedOf(message: Message): { asked: AskedPage[]; titles: string[] } {
  const asked = message.questionAsked ?? (message.question ? [{ page: message.question, replies: [] }] : []);
  return { asked, titles: message.questionTitles ?? [] };
}

/** An option as the card draws it: its number and the digit key that picks it (1 to 9). */
export interface NumberedOption {
  number: number;
  key?: string;
  label: string;
  detail?: string;
  recommended: boolean;
  selected: boolean;
  /** The button data that picks it. */
  data: string;
}

/** A question card's options, numbered by the kit; none once it takes no answer. */
export function numberedOptions(question: Wire.Question): NumberedOption[] {
  return JSON.parse(questionOptions(JSON.stringify(question)));
}

/** What a digit key does on a question card: the button data to send, and whether that sends the answer or only picks; none when it numbers no option. */
export function keyAnswer(question: Wire.Question, digit: number): { data: string; submits: boolean } | undefined {
  const json = questionKeyAnswer(JSON.stringify(question), digit);
  return json ? JSON.parse(json) : undefined;
}
