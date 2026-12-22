// The chat, or what else a page's frame is shown in, stays where it is when the page's own code scrolls it.
import { useCallback, useEffect, useRef } from "react";
import { glides, movedOurselves, scrollOurselves } from "./answerGuard";

/** A page's word that it may scroll, and what that scrolled, either first, come at most this far apart, in ms. */
const NEAR = 100;
/** The owner's scrolling goes on this long after its last sign, in ms. */
const HANDS = 250;
/** A key's glide lasts at most this long, in ms. */
const KEY_GLIDE = 1_000;
/** Each lasts this many drawn frames at least: a busy app hears of both late, but draws none meanwhile. */
const FRAMES = 6;

/** Whether something was so just now: `ms` ago at most, or `FRAMES` frames. */
function lately(ms: number) {
  let left = 0;
  let at = 0;
  let frame = 0;
  const next = () => {
    left -= 1;
    frame = left > 0 || performance.now() - at < ms ? requestAnimationFrame(next) : 0;
  };
  return {
    mark() {
      left = FRAMES;
      at = performance.now();
      frame ||= requestAnimationFrame(next);
    },
    holds: () => frame !== 0,
    stop: () => cancelAnimationFrame(frame),
  };
}

/** The nearest ancestor that scrolls, else the window (null). */
export function scroller(element: HTMLElement): HTMLElement | null {
  for (let at = element.parentElement; at; at = at.parentElement) {
    const overflow = getComputedStyle(at).overflowY;
    if (overflow === "auto" || overflow === "scroll") return at;
  }
  return null;
}

type Word = "moves" | "held" | "swiped";

/** One scrolled box and every page in it. */
interface Watch {
  hear(word: Word): void;
  stop(): void;
  pages: number;
}
const watched = new WeakMap<HTMLElement, Watch>();

/**
 * Puts `box` back when it moved near a page's `moves` and neither the app nor the owner's wheel, finger, key or held
 * mouse button was moving it. A box that stood at its end is at its end again if it grew meanwhile.
 */
function watch(box: HTMLElement): Watch {
  const look = () => ({ top: box.scrollTop, room: box.scrollHeight - box.clientHeight, ours: movedOurselves(box) });
  let stood = look();
  const told = lately(NEAR);
  const hands = lately(HANDS);
  const jumped = lately(NEAR);
  let moved: { by: number; end: boolean } | undefined;
  /** What the owner scrolls with, when it began, and their last step. */
  let by: "wheel" | "finger" | "key" = "wheel";
  let began = 0;
  let step = 0;
  /** A mouse button is held in the box, on its scrollbar or in a selection. */
  let pressed = false;

  const takes = (tool: typeof by) => {
    if (tool !== by || !hands.holds()) step = 0;
    by = tool;
    began = performance.now();
    hands.mark();
  };
  /** Whether a step of `go` px is the owner's. */
  const owners = (go: number): boolean => {
    if (pressed) return true;
    if (!hands.holds()) return false;
    // A key goes as far as it likes, for as long as its glide lasts.
    if (by === "key") {
      if (performance.now() - began < KEY_GLIDE && step * go >= 0) hands.mark();
      step = go;
      return true;
    }
    // A leap in the middle of a turn of the wheel or a swipe is no part of it.
    if (Math.abs(go) > box.clientHeight / 2) return false;
    // A swipe let go runs on, ever slower.
    if (by === "finger" && step * go > 0 && Math.abs(go) <= Math.abs(step) + 2) hands.mark();
    step = go;
    return true;
  };
  const undo = (jump: { by: number; end: boolean }) => {
    moved = undefined;
    scrollOurselves(box, () => box.scrollTo({ top: jump.end ? box.scrollHeight : box.scrollTop - jump.by, behavior: "instant" }));
    stood = look();
  };
  const scrolled = (event: Event) => {
    if (event.target !== box) return;
    const was = stood;
    stood = look();
    const go = stood.top - was.top - (stood.ours - was.ours);
    // Shorter than where it stood, the browser puts it at its end.
    const cut = go < 0 && stood.room < was.room && stood.top >= stood.room - 1;
    if (Math.abs(go) < 1 || cut || glides(box) || owners(go)) return;
    const jump = { by: go, end: was.room - was.top < 1 && stood.room > was.room && stood.ours === was.ours };
    if (!told.holds()) {
      moved = jump;
      return jumped.mark();
    }
    // Nothing else hears of it.
    event.stopImmediatePropagation();
    undo(jump);
  };
  const keyed = (event: KeyboardEvent) => {
    const typing = event.target instanceof Element && event.target.closest("input, textarea, [contenteditable]");
    if (event.key === "Tab" || (!typing && /^( |Page|Home|End|Arrow)/.test(event.key))) takes("key");
  };
  const press = (event: PointerEvent) => {
    if (event.pointerType === "mouse") pressed = true;
  };
  /** A scrollbar let go may say so only with the next move. */
  const release = (event: PointerEvent) => {
    if (!pressed || (event.type === "pointermove" && event.buttons)) return;
    pressed = false;
    takes("key");
  };
  const wheel = () => takes("wheel");
  const swipe = () => takes("finger");
  box.addEventListener("scroll", scrolled, { capture: true, passive: true });
  box.addEventListener("wheel", wheel, { passive: true });
  box.addEventListener("touchmove", swipe, { passive: true });
  box.addEventListener("pointerdown", press, { passive: true });
  for (const kind of ["pointerup", "pointercancel", "pointermove"] as const) window.addEventListener(kind, release, true);
  window.addEventListener("keydown", keyed, true);
  return {
    pages: 0,
    hear(word) {
      if (word !== "moves") return takes(word === "held" ? "wheel" : "finger");
      told.mark();
      if (moved && jumped.holds()) undo(moved);
    },
    stop() {
      for (const mark of [told, hands, jumped]) mark.stop();
      box.removeEventListener("scroll", scrolled, { capture: true });
      box.removeEventListener("wheel", wheel);
      box.removeEventListener("touchmove", swipe);
      box.removeEventListener("pointerdown", press);
      for (const kind of ["pointerup", "pointercancel", "pointermove"] as const) window.removeEventListener(kind, release, true);
      window.removeEventListener("keydown", keyed, true);
    },
  };
}

/** Takes the words of the page in `frame` (`kit/pageScroll.ts`), and keeps the box around it where it is. */
export function usePageStays(frame: React.RefObject<HTMLElement | null>): (word: Word) => void {
  const hear = useRef<(word: Word) => void>(() => undefined);
  useEffect(() => {
    const box = frame.current && scroller(frame.current);
    if (!box) return;
    const at = watched.get(box) ?? watch(box);
    watched.set(box, at);
    at.pages += 1;
    hear.current = at.hear;
    return () => {
      hear.current = () => undefined;
      at.pages -= 1;
      if (at.pages) return;
      at.stop();
      watched.delete(box);
    };
  }, [frame]);
  return useCallback((word) => hear.current(word), []);
}
