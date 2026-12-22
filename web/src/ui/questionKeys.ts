// The open chat's newest question takes the digits: 1–9 answer with that option.
// Digits otherwise open the sidebar's rows, so the list's keys give way only while a card is waiting.
let answer: ((number: number) => boolean) | undefined;

/** Registers the card that takes the digits; returns its removal. */
export function takeDigits(handler: (number: number) => boolean): () => void {
  answer = handler;
  return () => {
    if (answer === handler) answer = undefined;
  };
}

/** Answers the waiting question with option `key`, when one is waiting and has it. A key held down (`repeat`) is taken
 * and answers nothing: it may have been pressed for another question. */
export function answerByDigit(key: string, repeat: boolean): boolean {
  return !!answer && (repeat || answer(Number(key)));
}
