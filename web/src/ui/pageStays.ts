// The chat, or what else a page's frame is shown in, stays where it is when the page's own code scrolls it.
import { useCallback, useEffect, useRef } from "react";
import { movedOurselves, scrollOurselves } from "./answerGuard";

/** A page's word that it may scroll, and what that scrolled, either first, come at most this far apart, in ms. */
const NEAR = 100;
/** The owner's scrolling goes on this long after its last sign, in ms. */
const HANDS = 150;

/** The nearest ancestor that scrolls, else the window (null). */
export function scroller(element: HTMLElement): HTMLElement | null {
  for (let at = element.parentElement; at; at = at.parentElement) {
    const overflow = getComputedStyle(at).overflowY;
    if (overflow === "auto" || overflow === "scroll") return at;
  }
  return null;
}

/**
 * Takes a page's word (`kit/pageScroll.ts`): `moves`, its code may have scrolled the box around `frame`; `held`, the owner
 * scrolls over the page. What moved the box near a `moves`, but for the app's own scrolling and the owner's, is undone; a
 * box that stood at its end is at its end again, however it grew meanwhile.
 */
export function usePageStays(frame: React.RefObject<HTMLElement | null>): (word: "moves" | "held") => void {
  const hear = useRef<(word: "moves" | "held") => void>(() => undefined);
  useEffect(() => {
    const box = frame.current && scroller(frame.current);
    if (!box) return;
    const look = () => ({ top: box.scrollTop, room: box.scrollHeight - box.clientHeight, ours: movedOurselves(box) });
    let stood = look();
    let told = -Infinity;
    let hands = -Infinity;
    let moved: { at: number; by: number; end: boolean } | undefined;
    const undo = ({ by, end }: { by: number; end: boolean }) => {
      moved = undefined;
      scrollOurselves(box, () => box.scrollTo({ top: end ? box.scrollHeight : box.scrollTop - by, behavior: "instant" }));
      stood = look();
    };
    const scrolled = (event: Event) => {
      const was = stood;
      const now = performance.now();
      stood = look();
      const by = stood.top - was.top - (stood.ours - was.ours);
      // Shorter than where it stood, the browser puts it at its end.
      const cut = by < 0 && stood.room < was.room && stood.top >= stood.room - 1;
      if (Math.abs(by) < 1 || cut) return;
      const owners = now - hands < HANDS;
      if (owners) hands = now;
      // A leap in the middle of their scrolling is no part of it.
      if (owners && Math.abs(by) <= box.clientHeight / 2) return;
      const jump = { at: now, by, end: was.room - was.top < 80 };
      if (now - told >= NEAR) return void (moved = owners ? undefined : jump);
      // Nothing else hears of it.
      event.stopImmediatePropagation();
      undo(jump);
    };
    const held = () => void (hands = performance.now());
    const keyed = (event: KeyboardEvent) => {
      const typing = event.target instanceof Element && event.target.closest("input, textarea, [contenteditable]");
      if (!typing && /^( |Page|Home|End|Arrow)/.test(event.key)) held();
    };
    hear.current = (word) => {
      if (word === "held") return held();
      told = performance.now();
      if (moved && told - moved.at < NEAR) undo(moved);
    };
    box.addEventListener("scroll", scrolled, { capture: true, passive: true });
    for (const kind of ["wheel", "touchmove", "pointerdown"]) box.addEventListener(kind, held, { passive: true });
    window.addEventListener("keydown", keyed, true);
    return () => {
      hear.current = () => undefined;
      box.removeEventListener("scroll", scrolled, { capture: true });
      for (const kind of ["wheel", "touchmove", "pointerdown"]) box.removeEventListener(kind, held);
      window.removeEventListener("keydown", keyed, true);
    };
  }, [frame]);
  return useCallback((word) => hear.current(word), []);
}
