// An agent's timer: its text, a live countdown in big light numerals over a bar that
// empties, and Cancel; then one line saying that it finished, or that it was cancelled.
import { BellRing, TimerOff } from "lucide-react";
import { useEffect, useState } from "react";
import { alertLabel } from "../kit/alerts";
import { type Message, sourceLabel } from "../kit/models";
import { type Timer, countdown, elapsed, secondsLeft } from "../kit/timers";
import { formatTime } from "../kit/time";
import { store } from "../model/store";
import { BigNumerals, Button, cx } from "./common";

/** The time now, a few times a second while `active`. */
function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(timer);
  }, [active]);
  return now;
}

export function TimerCard({ message, timer, highlighted }: { message: Message; timer: Timer; highlighted?: boolean }) {
  return timer.state === "running" ? <Running message={message} timer={timer} highlighted={highlighted} /> : <Ended message={message} timer={timer} highlighted={highlighted} />;
}

function Running({ message, timer, highlighted }: { message: Message; timer: Timer; highlighted?: boolean }) {
  const now = useNow(true);
  const [cancelling, setCancelling] = useState(false);
  const left = countdown(secondsLeft(timer, now));
  const source = sourceLabel(message);
  return (
    <div className={cx("bubble card timer-card", highlighted && "is-found")} role="group" aria-label="Timer">
      <div className="card__head">
        <span className="timer-card__text">{message.text || "Timer"}</span>
        <span className="card__end num">Rings at {formatTime(new Date(timer.endsMs))}</span>
      </div>
      <div className="timer-card__count">
        <BigNumerals
          value={
            <span role="timer" aria-live="off" aria-label={`${left} left`}>
              {left}
            </span>
          }
        />
        <Button
          size="sm"
          busy={cancelling}
          onClick={async () => {
            setCancelling(true);
            await store.cancelTimer(timer.id);
            setCancelling(false);
          }}
        >
          Cancel
        </Button>
      </div>
      <span className="timer-card__bar" aria-hidden>
        <span style={{ transform: `scaleX(${1 - elapsed(timer, message.ts, now)})` }} />
      </span>
      {source && <span className="alert-source">{source}</span>}
    </div>
  );
}

/** One line: its text, how it ended and when. The bell plays its sound again. */
function Ended({ message, timer, highlighted }: { message: Message; timer: Timer; highlighted?: boolean }) {
  const source = sourceLabel(message);
  const sound = timer.state === "done" ? message.alert : undefined;
  return (
    <div className={cx("bubble timer-line", highlighted && "is-found")} role="group" aria-label="Timer">
      {sound ? (
        <button type="button" className="icon-button" onClick={() => store.alerts.play(sound)} aria-label={`Play the ${alertLabel(sound).toLowerCase()} again`} title={`${alertLabel(sound)}: play again`}>
          <BellRing size={16} aria-hidden />
        </button>
      ) : (
        <span className="timer-line__icon" aria-hidden>
          {timer.state === "done" ? <BellRing size={16} /> : <TimerOff size={16} />}
        </span>
      )}
      <span className="timer-line__words">
        <span className="timer-card__text">
          {message.text || "Timer"} {timer.state === "done" ? "finished" : "cancelled"}
        </span>
        <span className="timer-line__facts num">
          {" · "}
          {timer.state === "done" ? formatTime(new Date(timer.endsMs)) : `was due at ${formatTime(new Date(timer.endsMs))}`}
        </span>
        {source && <span className="alert-source">{source}</span>}
      </span>
    </div>
  );
}
