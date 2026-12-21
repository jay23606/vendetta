// Voice clip playback, voice note recording, mark note field, and send panel for MarkEditor.
import { ArrowUp, Mic, MicOff, Trash2 } from "lucide-react";
import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type DraftMark, type MarkDraft, type VoiceClip, markDuration } from "../../kit/marks";
import { Recorder } from "../../model/recorder";
import { store } from "../../model/store";
import { Spinner, cx } from "../common";
import { AudioBubble } from "../Media";
import { NO_VOICE } from "./context";

/** A recording kept in this browser, which plays here. */
export function ClipPlayer({ clip }: { clip: VoiceClip }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    void store.marks.url(clip.id).then((u) => setUrl(u ?? null));
  }, [clip.id]);
  return <AudioBubble blob={{ id: clip.id, mime: clip.mime, size: clip.size, duration: clip.duration }} owner={false} url={url} />;
}

/**
 * Hold to speak, as in the message box, or tap to keep recording until
 * tapped again; dimmed where Vendetta can't transcribe. `limit` is the
 * seconds the send's other recordings leave.
 */
export function MicButton({ transcription, limit, onRecorded, onActive, label }: { transcription: boolean; limit: number; onRecorded: (clip: VoiceClip) => void; onActive?: (active: boolean) => void; label: string }) {
  const recorder = useMemo(() => new Recorder(), []);
  const [, setTick] = useState(0);
  const press = useRef<{ at: number; locked: boolean } | undefined>(undefined);
  useEffect(() => {
    recorder.onChange = () => setTick((t) => t + 1);
    return () => void recorder.finish(true);
  }, [recorder]);
  useEffect(() => onActive?.(recorder.active), [recorder.active, onActive]);
  const finish = useCallback(async () => {
    const note = await recorder.finish();
    if (!note) return store.showToast("Too short to keep.", true);
    onRecorded(await store.marks.keepClip(note.data, note.duration));
  }, [recorder, onRecorded]);
  // At the send's limit, recording stops and is kept.
  useEffect(() => {
    if (recorder.active && (recorder.limitReached || recorder.elapsed >= limit)) void finish();
  });
  if (!transcription) {
    return (
      <button type="button" className="icon-button mic-button is-off" onClick={() => store.showToast(NO_VOICE)} aria-label="Voice notes unavailable" title={NO_VOICE}>
        <MicOff size={18} />
      </button>
    );
  }
  if (limit <= 0 && !recorder.active) {
    return (
      <button type="button" className="icon-button mic-button is-off" onClick={() => store.showToast("The send's recordings already take all the time one send has.", true)} aria-label="No recording time left">
        <MicOff size={18} />
      </button>
    );
  }
  return (
    <span className="mic">
      {recorder.active && (
        <span className="mic__bar" role="status">
          <span className="mic__dot" aria-hidden />
          <span className="num">{markDuration(recorder.elapsed * 1000)}</span>
          <button type="button" className="btn btn--ghost btn--sm" onClick={() => void recorder.finish(true)}>
            Cancel
          </button>
        </span>
      )}
      <button
        type="button"
        className={cx("icon-button mic-button", recorder.active && "is-recording")}
        aria-label={recorder.active ? "Stop recording" : label}
        title={recorder.active ? "Stop recording" : `${label}: hold to speak, or tap to start and stop`}
        data-testid="mark-mic"
        onPointerDown={async (event) => {
          if (event.button !== 0) return;
          if (recorder.active) {
            // A tapped recording ends with the next tap.
            press.current = undefined;
            return void finish();
          }
          press.current = { at: performance.now(), locked: false };
          if (!(await recorder.start())) {
            press.current = undefined;
            return store.showToast("The microphone is not available.", true);
          }
          recorder.maxDuration = limit;
        }}
        onPointerUp={() => {
          const p = press.current;
          press.current = undefined;
          if (!p || !recorder.active) return;
          // A quick tap keeps recording until tapped again; a hold ends on release.
          if (performance.now() - p.at < 350) return;
          void finish();
        }}
      >
        <Mic size={18} />
      </button>
    </span>
  );
}

/** The selected mark's note, under the picture so its place stays in view: typed, spoken, or both. */
export function NoteField({ mark, field, autoFocus, transcription, voiceLeft, onNote, onVoice }: { mark: DraftMark; field: RefObject<HTMLTextAreaElement | null>; autoFocus?: boolean; transcription: boolean; voiceLeft: number; onNote: (text: string) => void; onVoice: (clip: VoiceClip | undefined) => void }) {
  return (
    <div className="note-field">
      <span className="mark-badge is-selected">{mark.number}</span>
      <div className="note-field__body">
        {mark.voice && (
          <div className="note-field__voice">
            <ClipPlayer clip={mark.voice} />
            <button type="button" className="icon-button icon-button--danger" onClick={() => onVoice(undefined)} aria-label="Delete recording" data-testid="note-voice-delete">
              <Trash2 size={14} />
            </button>
          </div>
        )}
        <textarea
          ref={field}
          autoFocus={autoFocus}
          className="input note-field__text"
          rows={1}
          value={mark.note}
          placeholder={`Note for mark ${mark.number}: what should change here?`}
          onChange={(event) => onNote(event.target.value)}
          data-testid="note-field"
          aria-label={`Note for mark ${mark.number}`}
        />
      </div>
      <MicButton transcription={transcription} limit={voiceLeft} onRecorded={(clip) => onVoice(clip)} label={`Speak the note for mark ${mark.number}`} />
    </div>
  );
}

/** Under the picture, ready to send: what goes, optional words or a spoken reply, and Send. */
export function SendPanel({
  draft,
  pictures,
  sending,
  problem,
  transcription,
  voiceLeft,
  onText,
  onVoice,
  onSend,
}: {
  draft: MarkDraft;
  pictures: number;
  sending: boolean;
  problem?: string;
  transcription: boolean;
  voiceLeft: number;
  onText: (text: string) => void;
  onVoice: (clip: VoiceClip | undefined) => void;
  onSend: () => void;
}) {
  const [recording, setRecording] = useState(false);
  const spoken = draft.marks.filter((m) => m.voice).length;
  const count = draft.marks.length;
  const summary = [`${count === 1 ? "1 mark" : `${count} marks`}${pictures > 0 ? ` on ${pictures === 1 ? "1 picture" : `${pictures} pictures`}` : ""}`, spoken > 0 ? `${spoken} spoken` : undefined].filter(Boolean).join(" · ");
  return (
    <div className="send-panel" data-testid="marks-send-panel">
      <p className="send-panel__summary">{summary}</p>
      <div className="send-panel__row">
        {draft.replyVoice ? (
          <div className="send-panel__voice">
            <ClipPlayer clip={draft.replyVoice} />
            <button type="button" className="icon-button icon-button--danger" onClick={() => onVoice(undefined)} aria-label="Delete spoken reply">
              <Trash2 size={14} />
            </button>
          </div>
        ) : (
          !recording && (
            <textarea
              className="input send-panel__text"
              rows={1}
              value={draft.text}
              placeholder="Add a message (optional)"
              onChange={(event) => onText(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
                  event.preventDefault();
                  onSend();
                }
              }}
              data-testid="marks-text"
              aria-label="Message"
            />
          )
        )}
        {!draft.replyVoice && (!draft.text || recording) && <MicButton transcription={transcription} limit={voiceLeft} onRecorded={onVoice} onActive={setRecording} label="Speak the reply" />}
        {sending ? (
          <Spinner />
        ) : (
          !recording && (
            <button type="button" className="send-panel__send" onClick={onSend} aria-label="Send marks" title="Send marks" data-testid="marks-send-confirm">
              <ArrowUp size={18} />
            </button>
          )
        )}
      </div>
      {problem && (
        <p className="send-panel__problem" role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}
