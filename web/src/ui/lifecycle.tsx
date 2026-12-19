// Snooze and Settle in a chat's menu and the palette: the kit's choices, the store's calls, a time to pick.
import { AlarmClock, AlarmClockOff, CircleCheck, RotateCcw } from "lucide-react";
import { useState } from "react";
import { snoozeChoices } from "../kit/lists";
import { store } from "../model/store";
import { Button, Dialog, type MenuItem } from "./common";

const offsetMin = () => -new Date().getTimezoneOffset();

/** The Snooze item with its choices beneath; "Pick a time…" calls `ask`. */
export function snoozeItem(topic: string, label: string, ask: () => void, size = 15): MenuItem {
  return {
    label,
    icon: <AlarmClock size={size} />,
    items: snoozeChoices(Date.now(), offsetMin()).map((choice) => ({
      label: choice.title,
      onSelect: () => (choice.untilMs === null ? ask() : void store.snoozeAgent(topic, choice.untilMs)),
    })),
  };
}

export const lifecycleIcons = {
  snooze: <AlarmClock size={15} />,
  unsnooze: <AlarmClockOff size={15} />,
  settle: <CircleCheck size={15} />,
  unsettle: <RotateCcw size={15} />,
};

/** Runs Unsnooze, Settle and Unsettle; Snooze asks for its choice first. */
export function runLifecycle(action: "unsnooze" | "settle" | "unsettle", topic: string) {
  if (action === "unsnooze") return void store.unsnoozeAgent(topic);
  return void store.settleAgent(topic, action === "settle");
}

const local = (ms: number) => {
  const d = new Date(ms - new Date(ms).getTimezoneOffset() * 60000);
  return d.toISOString().slice(0, 16);
};

/** Picks the time a chat comes back at. */
export function SnoozeDialog({ topic, onClose }: { topic: string; onClose: () => void }) {
  const [at, setAt] = useState(() => local(Date.now() + 3600_000));
  const ms = new Date(at).getTime();
  const valid = Number.isFinite(ms) && ms > Date.now();
  return (
    <Dialog
      title="Snooze until"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            disabled={!valid}
            onClick={() => {
              void store.snoozeAgent(topic, ms);
              onClose();
            }}
          >
            Snooze
          </Button>
        </>
      }
    >
      <label className="field">
        <span className="field__label">Comes back at</span>
        <input type="datetime-local" value={at} min={local(Date.now())} onChange={(e) => setAt(e.target.value)} autoFocus />
      </label>
    </Dialog>
  );
}
