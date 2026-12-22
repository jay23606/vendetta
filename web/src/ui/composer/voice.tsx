// Voice recording controls, recording bar, quick voice notes, and voice mode button.
import { ArrowUp, AudioLines, ChevronLeft, ChevronUp, Lock, LockOpen, Mic, Trash2 } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { clock } from "../../kit/time";
import { leftLabel } from "../../kit/voice";
import { Recorder, type VoiceNote } from "../../model/recorder";
import { store, useApp, voiceModeOn } from "../../model/store";
import { Button, Dialog, cx } from "../common";

/** Talk instead of typing: voice mode, beside the mic while nothing is typed. */
export function VoiceModeButton({ topic }: { topic?: string }) {
  const voiceOn = useApp(voiceModeOn);
  if (!voiceOn) return null;
  return <Button size="sm" variant="ghost" className="composer__voice" icon={<AudioLines size={17} />} onClick={() => store.startVoiceMode(topic)} title="Voice mode: talk with the agent and hear its replies" label="Voice mode" />;
}

/** Hold to record and release to send; slide left to cancel, or up to lock and keep recording hands-free. `waits`: why it records nothing now, said to a pointer, a screen reader and a press. */
export function VoiceButton({ recorder, onNote, cancelling, setCancelling, waits }: { waits?: string; recorder: Recorder; onNote: (note: VoiceNote) => void; cancelling: boolean; setCancelling: (v: boolean) => void }) {
  const press = useRef<{ began: number; x: number; y: number; sendsLocked: boolean; settled: boolean } | null>(null);
  const [lift, setLift] = useState(0);
  const [holding, setHolding] = useState(false);
  const level = useApp(() => recorder.level);
  const locked = useApp(() => recorder.locked);

  const begin = async (lock: boolean) => {
    if (!(await recorder.start())) {
      if (press.current) press.current.settled = true;
      setHolding(false);
      // A slide up while the microphone was starting locked a recording that never began.
      recorder.locked = false;
      store.changed();
      store.showToast("Microphone access is needed for voice notes.", true);
      return;
    }
    if (lock && recorder.active) {
      recorder.locked = true;
      store.changed();
    }
  };
  const sendLocked = () => {
    void recorder.finish().then((note) => (note ? onNote(note) : store.showToast("Too short to send.", true)));
  };
  return (
    <div className={cx("voice-button", holding && "is-holding", cancelling && "is-cancelling", locked && "is-locked")}>
      {holding && (
        <span className="lock-hint" style={{ transform: `translate(-50%, ${-lift * 34}px)` }} aria-hidden>
          {lift > 0.85 ? <Lock size={14} /> : <LockOpen size={14} />}
          <ChevronUp size={12} className="lock-hint__chevron" style={{ opacity: 1 - lift }} />
        </span>
      )}
      {holding && <span className="voice-button__halo" style={{ transform: `scale(${1 + level * 0.6})` }} aria-hidden />}
      <button
        type="button"
        className="voice-button__core"
        aria-label={locked ? "Send voice message" : "Record a voice message"}
        title={waits ?? (locked ? "Send voice message" : "Hold to record, slide up to lock")}
        aria-disabled={!!waits || undefined}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          if (waits) return store.showToast(waits);
          event.currentTarget.setPointerCapture(event.pointerId);
          press.current = { began: performance.now(), x: event.clientX, y: event.clientY, sendsLocked: recorder.locked, settled: false };
          if (!recorder.locked) {
            setHolding(true);
            begin(false);
          }
        }}
        onPointerMove={(event) => {
          const current = press.current;
          // The gesture counts from the press, not from when the microphone is live: a microphone can take
          // a moment to start, and a slide made meanwhile would otherwise be lost.
          if (!current || current.sendsLocked || current.settled) return;
          const dx = event.clientX - current.x;
          const dy = event.clientY - current.y;
          setLift(Math.min(1, Math.max(0, -dy / 70)));
          const cancel = dx < -45;
          if (cancel !== cancelling) setCancelling(cancel);
          if (dx < -90) {
            current.settled = true;
            setCancelling(false);
            setHolding(false);
            setLift(0);
            recorder.finish(true);
          } else if (dy < -70) {
            current.settled = true;
            recorder.locked = true;
            setHolding(false);
            setLift(0);
            store.changed();
          }
        }}
        onPointerUp={() => {
          const current = press.current;
          press.current = null;
          setLift(0);
          setHolding(false);
          setCancelling(false);
          if (!current) return;
          if (current.sendsLocked) sendLocked();
          else if (current.settled) return;
          else if (performance.now() - current.began < 300) {
            // Too short to be a hold: drop it and say how recording works.
            recorder.finish(true);
            store.showToast("Hold to record. Slide up to lock.");
          } else {
            void recorder.finish().then((note) => note && onNote(note));
          }
        }}
        onPointerCancel={() => {
          press.current = null;
          setHolding(false);
          setLift(0);
          if (!recorder.locked) recorder.finish(true);
        }}
        onKeyDown={(event) => {
          // From the keyboard, Enter or Space records hands-free and sends when pressed again.
          if (event.key !== "Enter" && event.key !== " ") return;
          event.preventDefault();
          if (waits) store.showToast(waits);
          else if (recorder.locked) sendLocked();
          else if (!recorder.active) begin(true);
        }}
      >
        {locked ? <ArrowUp size={18} /> : <Mic size={18} />}
      </button>
    </div>
  );
}

/** How long a recording may go on, once a minute or less is left: it is sent when this runs out. */
function TimeLeft({ recorder }: { recorder: Recorder }) {
  const left = useApp(() => recorder.timeLeft);
  if (left === undefined) return null;
  return (
    <span className="recording__left num" role="timer" aria-label={`${left} ${left === 1 ? "second" : "seconds"} left`} title="Sent when the time runs out">
      {leftLabel(left)}
    </span>
  );
}

export function RecordingBar({ recorder, cancelling }: { recorder: Recorder; cancelling: boolean }) {
  const elapsed = useApp(() => recorder.elapsed);
  const levels = useApp(() => recorder.levels);
  const locked = useApp(() => recorder.locked);
  return (
    <div className={cx("recording", cancelling && "is-cancelling")} role="status" aria-label="Recording">
      {locked && (
        <button type="button" className="icon-button icon-button--danger" onClick={() => recorder.finish(true)} aria-label="Delete recording" title="Delete recording">
          <Trash2 size={16} />
        </button>
      )}
      <span className="recording__dot" aria-hidden />
      <span className="recording__time num">{clock(elapsed)}</span>
      <TimeLeft recorder={recorder} />
      <span className="recording__wave" aria-hidden>
        {levels.map((l, i) => (
          <span key={i} style={{ height: `${Math.max(10, l * 100)}%`, opacity: 0.35 + (0.65 * i) / levels.length }} />
        ))}
      </span>
      {!locked && (
        <span className="recording__cancel">
          <ChevronLeft size={14} aria-hidden /> Slide to cancel
        </span>
      )}
    </div>
  );
}

/**
 * Records a voice note for a chat from the list, without opening it: recording
 * starts at once, Send sends it, and Delete or closing drops it.
 */
export function QuickVoiceNote({ topic, title, onClose }: { topic: string; title: string; onClose: () => void }) {
  const recorderRef = useRef<Recorder>(null);
  if (!recorderRef.current) {
    recorderRef.current = new Recorder();
    recorderRef.current.onChange = () => store.changed();
  }
  const recorder = recorderRef.current;
  const recording = useApp(() => recorder.active);
  const elapsed = useApp(() => recorder.elapsed);
  const levels = useApp(() => recorder.levels);
  const limit = useApp(() => recorder.limitReached);
  const send = useCallback(() => {
    const finished = recorder.finish();
    onClose();
    void finished.then((note) => {
      if (!note) return store.showToast("Too short to send.", true);
      // A note that fails waits in the chat, ready to send again.
      if (store.isOnline) store.showToast(`Voice note sent to ${title}`);
      else store.showToast(`Offline: the voice note waits unsent in ${title}.`, true);
      store.sendVoice(topic, note);
    });
  }, [recorder, onClose, title, topic]);
  // Where a note closed unsent waits, as the chat is named when it closes.
  const where = useRef({ topic, title });
  where.current = { topic, title };
  useEffect(() => {
    let open = true;
    recorder.start().then((ok) => {
      if (ok || !open) return;
      store.showToast("Microphone access is needed for voice notes.", true);
      onClose();
    });
    return () => {
      open = false;
      // Closed without Send or Delete, as by Escape: what was said waits unsent in the chat.
      const { topic: at, title: named } = where.current;
      void recorder.finish().then((note) => {
        if (!note) return;
        store.keepVoice(at, note, "Not sent: the voice note was closed");
        store.showToast(`The voice note waits unsent in ${named}`);
      });
    };
  }, [recorder, onClose]);
  useEffect(() => {
    if (limit) send();
  }, [limit, send]);
  return (
    <Dialog
      title="Voice note"
      onClose={onClose}
      className="quick-voice"
      footer={
        <>
          <Button
            variant="secondary"
            label="Delete"
            icon={<Trash2 size={15} />}
            onClick={() => {
              recorder.finish(true);
              onClose();
            }}
          />
          <Button variant="primary" label="Send" icon={<ArrowUp size={15} />} onClick={send} disabled={!recording} />
        </>
      }
    >
      <p className="muted small quick-voice__to">{title}</p>
      <div className="recording" role="status" aria-label="Recording">
        <span className="recording__dot" aria-hidden />
        <span className="recording__time num">{clock(elapsed)}</span>
        <TimeLeft recorder={recorder} />
        <span className="recording__wave" aria-hidden>
          {levels.map((l, i) => (
            <span key={i} style={{ height: `${Math.max(10, l * 100)}%`, opacity: 0.35 + (0.65 * i) / levels.length }} />
          ))}
        </span>
      </div>
    </Dialog>
  );
}
