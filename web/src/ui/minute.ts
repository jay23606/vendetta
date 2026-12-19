// One clock for every row's age: it ticks on the minute, so ages move together and a list of rows holds one timer.
import { useSyncExternalStore } from "react";

let minute = Math.floor(Date.now() / 60_000);
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setTimeout> | undefined;

function arm() {
  timer = setTimeout(() => {
    minute = Math.floor(Date.now() / 60_000);
    listeners.forEach((listener) => listener());
    if (listeners.size) arm();
  }, 60_000 - (Date.now() % 60_000) + 50);
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  // The minute it was last read may be long past.
  minute = Math.floor(Date.now() / 60_000);
  if (listeners.size === 1) arm();
  return () => {
    listeners.delete(listener);
    if (!listeners.size && timer) clearTimeout(timer);
  };
}

/** The current minute, as a number that changes on the minute while a row is shown. */
export const useMinute = () => useSyncExternalStore(subscribe, () => minute);
