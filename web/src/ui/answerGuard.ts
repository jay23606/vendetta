// What keeps a press meant for one request off the next.
import { useRef } from "react";
import { KIT } from "../kit/constants";

/**
 * Whether a request's answers hold still: for `KIT.answerGuardMs` after it took another's place on its chat's card. A
 * card's first request answers at once. `cards`: each chat's requests as they show, in their order.
 */
export function useAnswerGuard(cards: readonly { topic?: string; message?: string }[]): (message: string) => boolean {
  /** By chat and place, the last request that stood there. */
  const last = useRef(new Map<string, string>());
  const since = useRef(new Map<string, number>());
  const places = new Map<string, number>();
  for (const { topic = "", message } of cards) {
    if (!message) continue;
    const place = places.get(topic) ?? 0;
    places.set(topic, place + 1);
    const at = `${topic}/${place}`;
    const before = last.current.get(at);
    if (before === message) continue;
    if (before) since.current.set(message, performance.now());
    last.current.set(at, message);
  }
  for (const [message, ms] of since.current) if (performance.now() - ms >= KIT.answerGuardMs) since.current.delete(message);
  return (message) => performance.now() - (since.current.get(message) ?? -Infinity) < KIT.answerGuardMs;
}
