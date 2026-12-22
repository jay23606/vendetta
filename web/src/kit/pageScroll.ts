// The part of a page's first script (pages.ts) that says when the page's own code may move the chat around it.

/** How long after the owner's press on a page its script may scroll what the page is shown in. */
export const PAGE_SCROLL_WINDOW = 1_000;

/**
 * A browser scrolls every box around an element brought into view or focused, the chat around the
 * page's frame too. A page may do that only right after the owner's own press on it (a click, a tap
 * that is no scroll, a key). At any other time its script says `moves` as it calls what can scroll,
 * and the host puts the chat back (`ui/pageStays.ts`); inside the page all goes as the browser does
 * it. It says `held` while the owner scrolls over the page, which the host cannot see. A frame the
 * page writes itself (`srcdoc`) runs this too, and speaks through the page.
 *
 * `tell` takes the two words. The function runs as text, in the page: it uses nothing from here.
 */
function pageScroll(tell: (word: string) => void, WINDOW: number) {
  const native = { now: Date.now, apply: Reflect.apply };
  let press = 0;
  let held = 0;
  for (const kind of ["pointerup", "click", "keydown"]) addEventListener(kind, (e) => void (e.isTrusted && (press = native.now())), true);
  for (const kind of ["wheel", "touchmove"])
    addEventListener(
      kind,
      (e) => {
        if (!e.isTrusted || native.now() - held < 50) return;
        held = native.now();
        tell("held");
      },
      { capture: true, passive: true },
    );
  const moves = () => {
    if (native.now() - press > WINDOW) tell("moves");
  };
  const says = (on: object | undefined, names: string[]) => {
    const calls = on as Record<string, unknown> | undefined;
    for (const name of names) {
      const call = calls?.[name];
      if (!calls || typeof call !== "function") continue;
      calls[name] = {
        [name](this: unknown, ...args: unknown[]) {
          moves();
          return native.apply(call, this, args);
        },
      }[name];
    }
  };
  const w = window as unknown as Record<string, { prototype: object } | undefined>;
  says(Element.prototype, ["scrollIntoView", "scrollIntoViewIfNeeded"]);
  for (const kind of ["HTMLElement", "SVGElement", "MathMLElement"]) says(w[kind]?.prototype, ["focus"]);
  says(HTMLElement.prototype, ["click", "showPopover", "togglePopover"]);
  says(w.HTMLDialogElement?.prototype, ["show", "showModal"]);
  for (const kind of ["Form", "Input", "Select", "TextArea", "Button", "Output", "FieldSet", "Object"]) says(w[`HTML${kind}Element`]?.prototype, ["reportValidity"]);
  says(w.ElementInternals?.prototype, ["reportValidity"]);
  says(HTMLFormElement.prototype, ["requestSubmit"]);
  says(window, ["find"]);
  addEventListener("hashchange", moves);
  // What scrolled the page may have gone on to the chat, whatever it was.
  addEventListener("scroll", moves, { capture: true, passive: true });

  const MARK = "/*vendetta-scroll*/";
  const nested = `<script>${MARK}(${pageScroll})(function(word){parent.postMessage({vendettaScroll:word},"*")},${WINDOW})${["<", "/script>"].join("")}`;
  const frames = (root: ParentNode) => {
    for (const frame of root.querySelectorAll<HTMLIFrameElement>("iframe[srcdoc]")) if (!frame.srcdoc.includes(MARK)) frame.srcdoc = frame.srcdoc.replace(/^\s*(<!doctype[^>]*>)?/i, (start) => start + nested);
  };
  new MutationObserver(() => frames(document)).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ["srcdoc"] });
  addEventListener(
    "message",
    (e) => {
      const word = (e.data as { vendettaScroll?: unknown } | null)?.vendettaScroll;
      if (word !== "held" && word !== "moves") return;
      e.stopImmediatePropagation();
      if (word === "held") tell(word);
      else moves();
    },
    true,
  );
}

/** Runs in the first script, which has `port`. */
export const PAGE_SCROLL = `(${pageScroll})(function(word){port.postMessage({method:word})},${PAGE_SCROLL_WINDOW});`;
