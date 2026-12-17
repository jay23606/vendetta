// Chat rows ask the kit nothing as they draw: what they show is worked out once per state, and a
// row's menu and swipes only when they open (as iOS's testListedChatsAskTheKitNothingAsTheyDraw).
import { act, fireEvent, render } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { all, openApp, waitFor } from "../test/app";

/** Every call into the kit's WebAssembly while `on`, by name. */
const kit = vi.hoisted(() => ({ on: false, calls: [] as string[] }));

vi.mock("../kit/rust", async (importOriginal) => {
  const real = await importOriginal<Record<string, unknown>>();
  const counted = (name: string, f: (...args: unknown[]) => unknown) =>
    function (this: unknown, ...args: unknown[]) {
      if (kit.on) kit.calls.push(name);
      return f.apply(this, args);
    };
  const out: Record<string, unknown> = {};
  for (const [name, value] of Object.entries(real)) {
    const proto = typeof value === "function" ? (value as { prototype?: object }).prototype : undefined;
    const methods = proto ? Object.getOwnPropertyNames(proto).filter((m) => m !== "constructor" && typeof Object.getOwnPropertyDescriptor(proto, m)?.value === "function") : [];
    if (proto && methods.length) {
      // A class (the chat engine): its methods are counted on its prototype.
      for (const m of methods) Object.defineProperty(proto, m, { value: counted(`${name}.${m}`, (proto as Record<string, (...args: unknown[]) => unknown>)[m]), writable: true, configurable: true });
      out[name] = value;
    } else out[name] = typeof value === "function" ? counted(name, value as (...args: unknown[]) => unknown) : value;
  }
  return out;
});

type Page = { store: { state: { topics: Record<string, { id: string; title: string }> }; changed(): void }; TopicRow: typeof import("./TopicRow").TopicRow };

function List({ round, page: { store, TopicRow } }: { round: number; page: Page }) {
  const topics = Object.values(store.state.topics) as Parameters<typeof TopicRow>[0]["topic"][];
  // A new onConfirm each round draws every row again.
  return (
    <div className="sidebar">
      {topics.map((t) => (
        <TopicRow key={t.id} topic={t} title={t.title} selected={false} onConfirm={() => void round} query="" />
      ))}
    </div>
  );
}

test("listed chats ask the kit nothing as they draw again, and build no menu until one opens", async () => {
  const { store } = await openApp("#/");
  await waitFor(() => expect(all(".sidebar .row--chat").length).toBeGreaterThan(3));
  // The page's own modules: each page load imports them afresh.
  const page: Page = { store, TopicRow: (await import("./TopicRow")).TopicRow };
  expect(Object.keys(store.state.topics).length).toBeGreaterThan(3);
  kit.calls.length = 0;
  kit.on = true;
  const view = render(<List round={0} page={page} />);
  kit.on = false;
  // Drawn the first time, no row builds its menu or its swipes.
  expect(kit.calls.filter((name) => name === "chatMenu")).toEqual([]);
  kit.calls.length = 0;
  kit.on = true;
  view.rerender(<List round={1} page={page} />);
  // A store change with the chats as they were runs every row's readers again.
  store.changed();
  kit.on = false;
  expect(kit.calls).toEqual([]);
  view.unmount();
});

test("a row swiped open builds its swipes as the swipe starts, never as the finger moves, and not again while it rests open", async () => {
  const { store } = await openApp("#/");
  await waitFor(() => expect(all(".sidebar .row--chat").length).toBeGreaterThan(3));
  const page: Page = { store, TopicRow: (await import("./TopicRow")).TopicRow };
  const view = render(<List round={0} page={page} />);
  const row = view.container.querySelector<HTMLElement>(".row--chat")!;
  const menus = () => kit.calls.filter((name) => name === "chatMenu").length;
  const at = { pointerId: 7, isPrimary: true, pointerType: "touch", clientY: 20 };
  kit.calls.length = 0;
  kit.on = true;
  act(() => void fireEvent.pointerDown(row, { ...at, clientX: 300 }));
  // Built once, as the finger lands.
  expect(menus()).toBe(1);
  kit.calls.length = 0;
  for (const x of [280, 240, 200, 160, 140]) act(() => void window.dispatchEvent(new PointerEvent("pointermove", { ...at, clientX: x })));
  expect(row).toHaveClass("is-dragging");
  expect(menus()).toBe(0);
  act(() => void window.dispatchEvent(new PointerEvent("pointerup", { ...at, clientX: 140 })));
  expect(row).toHaveClass("is-open");
  kit.calls.length = 0;
  // Resting open, it draws again with what it has.
  view.rerender(<List round={1} page={page} />);
  store.changed();
  view.rerender(<List round={2} page={page} />);
  kit.on = false;
  expect(row).toHaveClass("is-open");
  expect(menus()).toBe(0);
  view.unmount();
});
