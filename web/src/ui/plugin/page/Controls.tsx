// Interactive controls (ToggleRow, SegmentedNode, PickerNode) for PluginPage.
import { Check, ChevronDown } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type UiAsk, type UiNode, type UiOn, pickerOptions, readOf, segmentOptions } from "../../../kit/ui";
import { uiBusyKey } from "../../../model/slices/ui";
import { store, useApp } from "../../../model/store";
import { Button, Spinner, Switch, cx } from "../../common";
import { AskDialog } from "../Ask";
import { UiIcon } from "../icons";
import { openingAs, text, toneClass, usePage } from "./context";
import { Span, spansOf } from "./RowsAndNotices";

/**
 * A row with a switch showing `value` (none without `on`): flipping it runs `on` (after `ask`, whose choice runs instead;
 * flipping it off after `confirm_off`), busy while its call runs or while the plugin says it is still applying it
 * (`busy`); the page's next patch shows the result. `locked` disables the switch. `spans` follow `status` on its line.
 */
export function ToggleRow({ k, node }: { k: string; node: UiNode }) {
  const c = usePage();
  const row = readOf(node).toggle_row;
  const { on, ask, title, value } = row ?? { title: "", value: false };
  const actions = row?.actions ?? [];
  const working = useApp((s) => [undefined, ...actions.map((a) => a.item)].some((item) => s.uiBusy.has(uiBusyKey(c.plugin, k, { page: c.pageId, item }))));
  /** What was asked for (the switch, or one of `actions`), shown as asked until the page's next patch of this row. */
  const [asked, setAsked] = useState<{ item?: number }>();
  const [asking, setAsking] = useState<{ ask: UiAsk; item?: number }>();
  useEffect(() => setAsked(undefined), [node]);
  useEffect(() => {
    if (working || !asked) return;
    // A patch that never comes frees the row all the same.
    const t = setTimeout(() => setAsked(undefined), 5000);
    return () => clearTimeout(t);
  }, [working, asked]);
  const run = async (target: UiOn, item?: number, choice?: number, fields?: Record<string, string>) => {
    if (!("action" in target)) return c.follow(target, k, item, choice);
    setAsked({ item });
    const outcome = await store.uiAction(c.plugin, k, { page: c.pageId, item, choice, ...(fields ? { context: { fields } } : {}) });
    if (outcome.kind !== "done") setAsked(undefined);
  };
  const confirmOff = row?.confirm_off;
  const flip = () => {
    if (!on) return;
    if (value && confirmOff) return c.onConfirm({ title: `Turn off ${title}?`, message: confirmOff, confirm: "Turn off", danger: true, onConfirm: () => void run(on) });
    if (ask) return setAsking({ ask });
    void run(on);
  };
  const busy = working || !!asked || row?.busy === true;
  const status = row?.status;
  // Where a settings value comes from, after its status.
  const source = row?.source;
  // After its status on its line, such as when a grant ends: times the app words and keeps current.
  const spans = spansOf(node);
  return (
    <div className={cx("entry", row?.locked && "is-locked")} role="listitem" aria-label={title}>
      <div className="entry__text">
        <span className="entry__top">
          <strong>{title}</strong>
          {status && <span className={cx("small", toneClass(row?.tone) ?? "muted")}>{status}</span>}
          {source && <span className="small muted entry__source">{source}</span>}
          {spans.length > 0 && (
            <span className={cx("small entry__spans", toneClass(node.tone) ?? "muted")}>
              {spans.map((span, i) => (
                <Span key={i} span={span} strip={false} />
              ))}
            </span>
          )}
        </span>
        {row?.detail && <span className="small muted">{row.detail}</span>}
      </div>
      {busy && <Spinner size={13} label="Working" />}
      {actions.map((a) => {
        const pressed = asked && asked.item === a.item ? !a.pressed : a.pressed;
        return (
          <Button
            key={a.item}
            size="sm"
            variant="ghost"
            className={cx("entry__everyone", pressed && "is-on")}
            icon={a.icon ? <UiIcon icon={a.icon} size={14} /> : undefined}
            pressed={pressed}
            label={a.aria}
            disabled={busy}
            onClick={() => (a.ask ? setAsking({ ask: a.ask, item: a.item }) : void run(a.on, a.item))}
          >
            {a.label}
          </Button>
        );
      })}
      {/* No `on`, no switch: a row that can't be changed, such as an unavailable one. */}
      {on && <Switch checked={asked && asked.item === undefined ? !value : value} label={title} disabled={busy || row?.locked} onChange={flip} />}
      {asking && <AskDialog ask={asking.ask} title={title} onClose={() => setAsking(undefined)} onChoose={(choice, fields) => void run(choice.on!, asking.item, choice.index, fields)} />}
    </div>
  );
}

/**
 * A segmented control whose options open the page's other views; the selected one is
 * this page's. Each option is a button, reached with Tab and the arrow keys.
 */
export function SegmentedNode({ k, node }: { k: string; node: UiNode }) {
  const c = usePage();
  const bar = useRef<HTMLDivElement>(null);
  const options = segmentOptions(node);
  if (!options.length) return null;
  const move = (e: React.KeyboardEvent<HTMLButtonElement>) => {
    const buttons = [...(bar.current?.querySelectorAll<HTMLButtonElement>(".segmented__option") ?? [])];
    const at = buttons.indexOf(e.currentTarget);
    const to = e.key === "ArrowRight" ? at + 1 : e.key === "ArrowLeft" ? at - 1 : e.key === "Home" ? 0 : e.key === "End" ? buttons.length - 1 : undefined;
    if (to === undefined || !buttons.length) return;
    e.preventDefault();
    buttons[(to + buttons.length) % buttons.length].focus();
  };
  return (
    <nav className={cx("ui-segmented", c.narrow && "is-narrow")} aria-label={text(node.label) || "Views"}>
      <div ref={bar} className="segmented">
        {options.map((o) => (
          <button
            key={o.item}
            type="button"
            className={cx("segmented__option", o.selected && "is-on")}
            aria-current={o.selected ? "page" : undefined}
            onClick={() => {
              if (!o.on) return;
              openingAs(c.plugin, o.on, o.label);
              c.follow(o.on, k, o.item);
            }}
            onKeyDown={move}
          >
            {o.short ? (
              <>
                <span className="segmented__full">{o.label}</span>
                <span className="segmented__short">{o.short}</span>
              </>
            ) : (
              <span>{o.label}</span>
            )}
            {o.count !== undefined && <span className="segmented__count num">{o.count.toLocaleString()}</span>}
          </button>
        ))}
      </div>
    </nav>
  );
}

/**
 * One choice among many of the same view, such as a change's revisions: closed, a button
 * with the chosen one's label; open, a list of whole rows, each its label over its spans,
 * the chosen one checked. Another opens its page in this one's place. The arrows, Home
 * and End move through the list, Enter picks, Escape and Tab close it.
 */
export function PickerNode({ k, node }: { k: string; node: UiNode }) {
  const c = usePage();
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const id = useId();
  const options = useMemo(() => pickerOptions(node), [node]);
  const chosen = options.find((o) => o.selected) ?? options[0];
  const label = text(node.label) || "Choose";

  // Opened, the chosen row takes the focus; a press outside closes it.
  useLayoutEffect(() => {
    if (!open) return;
    const rows = [...(list.current?.querySelectorAll<HTMLButtonElement>(".ui-picker__option") ?? [])];
    (rows.find((r) => r.getAttribute("aria-selected") === "true") ?? rows[0])?.focus();
    const away = (event: PointerEvent) => {
      if (!wrap.current?.contains(event.target as Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
  }, [open]);

  if (!chosen) return null;
  const close = (focus: boolean) => {
    setOpen(false);
    if (focus) button.current?.focus();
  };
  const pick = (o: (typeof options)[number]) => {
    if (!o.on) return close(true);
    setOpen(false);
    openingAs(c.plugin, o.on, c.page.title);
    c.follow(o.on, k, o.item, undefined, true);
  };
  const keys = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const rows = [...(list.current?.querySelectorAll<HTMLButtonElement>(".ui-picker__option") ?? [])];
    const at = rows.indexOf(document.activeElement as HTMLButtonElement);
    const to = e.key === "ArrowDown" ? at + 1 : e.key === "ArrowUp" ? at - 1 : e.key === "Home" ? 0 : e.key === "End" ? rows.length - 1 : undefined;
    if (to !== undefined && rows.length) {
      e.preventDefault();
      rows[Math.max(0, Math.min(rows.length - 1, to))].focus();
    } else if (e.key === "Escape") {
      // The list's Escape, never also the page's.
      e.preventDefault();
      e.stopPropagation();
      close(true);
    } else if (e.key === "Tab") close(false);
  };
  return (
    <div ref={wrap} className={cx("ui-picker", c.narrow && "is-narrow", open && "is-open")}>
      <button
        ref={button}
        type="button"
        className="ui-picker__button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? `${id}-list` : undefined}
        aria-label={`${label}: ${chosen.label}`}
        onClick={() => setOpen((v) => !v)}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            setOpen(true);
          }
        }}
      >
        <span className="ui-picker__chosen">{chosen.label}</span>
        <ChevronDown size={16} aria-hidden className="ui-picker__chevron" />
      </button>
      {open && (
        <div ref={list} id={`${id}-list`} className="ui-picker__list" role="listbox" aria-label={label} onKeyDown={keys}>
          {options.map((o) => (
            <button key={o.item} type="button" role="option" aria-selected={o.selected} className={cx("ui-picker__option", o.selected && "is-on")} onClick={() => pick(o)}>
              <span className="ui-picker__check" aria-hidden>
                {o.selected && <Check size={15} />}
              </span>
              <span className="ui-picker__text">
                <span className="ui-picker__label">{o.label}</span>
                {o.spans.length > 0 && (
                  <span className="ui-picker__spans">
                    {o.spans.map((span, i) => (
                      <Span key={i} span={span} strip={false} />
                    ))}
                  </span>
                )}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
