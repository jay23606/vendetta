// The owner's marks on one reply's photos, videos, and audio files: boxes and
// highlights, each with a note, on photos and paused frames, and frames and
// segments of videos and sounds. Closing keeps a draft; Send replies.
import { KIT } from "../kit/constants";
import { ChevronLeft, ChevronRight, Highlighter, Pause, Play, Trash2, Volume2, VolumeX, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  type DraftMark,
  type MarkDraft,
  type MarkRegion,
  type MediaItem,
  type VoiceClip,
  MAX_MARKS,
  addMark,
  draftProblem,
  findMark,
  fitted,
  frameMs,
  markPictures,
  markTime,
  marksOn,
  removeMark,
  updateMark,
  voiceProblem,
  voiceSecondsLeft,
} from "../kit/marks";
import { cueTable } from "../kit/cues";
import type * as Wire from "../kit/wire";
import type { EditorStart } from "../model/marks";
import { store, useApp } from "../model/store";
import { Spinner, cx } from "./common";
import { MarkCanvas, type MarkTool, TOOLS } from "./MarkCanvas";
import { markedJpeg } from "./markDrawing";
import { AudioStage, Scrubber, markers } from "./MarkTimeline";
import {
  MarkEditorContext,
  type MarkEditorState,
  NO_VOICE,
  editorParts,
  markableItems,
  openMarks,
  restored,
  useMarkEditor,
  wireBlob,
} from "./markEditor/context";
import { useMarkPlayer } from "./markEditor/useMarkPlayer";
import { NoteField, SendPanel } from "./markEditor/VoiceControls";
import { MarkRow, RepeatButton, StripThumb } from "./markEditor/StripAndList";

export { MarkEditorContext, type MarkEditorState, NO_VOICE, editorParts, markableItems, openMarks, useMarkEditor };

/** The editor, while one is open. */
export function MarkEditorHost() {
  const start = useApp((s) => s.marks.editing);
  const ready = useApp((s) => s.marks.ready);
  if (!start || !ready) return null;
  return <EditorFor key={`${start.topic}:${start.blob}`} start={start} />;
}

function EditorFor({ start }: { start: EditorStart }) {
  // The reply's media as it was when the editor opened.
  const [items] = useState(() => markableItems(start.topic, start.blob));
  useEffect(() => {
    if (!items?.length) store.marks.close();
  }, [items]);
  if (!items?.length) return null;
  return <MarkEditor items={items} start={start.blob} time={start.time ?? 0} onClose={() => store.marks.close()} />;
}

/** Keys the media viewer acts on, which never reach it while the editor is over it. */
const VIEWER_KEYS = new Set(["Escape", "ArrowLeft", "ArrowRight", " ", ",", ".", "+", "=", "-", "0"]);

const isTyping = (target: EventTarget | null) => target instanceof HTMLElement && !!target.closest("input, textarea, [contenteditable]");

export function MarkEditor({ items, start, time: startTime = 0, onClose }: { items: MediaItem[]; start: string; time?: number; onClose: () => void }) {
  const group = items[0].group;
  const transcription = useApp((s) => s.state.transcription);
  const voiceLimit = useApp((s) => s.state.voiceMaxSeconds) ?? KIT.voiceSeconds;
  const [current, setCurrent] = useState(items.some((i) => i.blob.id === start) ? start : items[0].blob.id);
  const [draft, setDraftState] = useState(() => restored(store.marks.draft(group), items));
  const [tool, setTool] = useState<MarkTool>("box");
  const [selected, setSelected] = useState<string>();
  /** A mark just made: its note takes the keyboard. */
  const [justAdded, setJustAdded] = useState<string>();
  const [composing, setComposing] = useState(false);
  const [sending, setSending] = useState(false);
  const [problem, setProblem] = useState<string>();
  const [pendingIn, setPendingIn] = useState<number>();
  const note = useRef<HTMLTextAreaElement>(null);

  const {
    media,
    item,
    video,
    audio,
    timed,
    time,
    timeMs,
    frameSlop,
    picture,
    pictures,
    duration,
    strips,
    waves,
    player,
    setPlayer,
    scrubbing,
    setScrubbing,
    setLiveTime,
    times,
    setTimes,
    frameProblem,
    setFrameProblem,
    clamped,
    onLoaded,
    onError,
    play,
    settle,
    stopLive,
    onFrame,
    seek,
    step,
    baseImage,
  } = useMarkPlayer({ items, current, start, startTime, draft, noteRef: note });

  const save = useCallback(
    (next: MarkDraft) => {
      setDraftState(next);
      store.marks.setDraft(group, next);
    },
    [group],
  );

  // What the marks reply to: the message of the first mark's media, so the message replied to carries a mark.
  const replyTo = (draft.marks[0] && items.find((i) => i.blob.id === draft.marks[0].blob)?.message) ?? items[0].message;

  // MARK: Marks

  const shown = marksOn(draft, current).filter((mark) => {
    // Cue suggestions are words, with no place on the picture.
    if (mark.cue) return false;
    if (!timed) return true;
    return !!mark.time && Math.abs(frameMs(mark.time) - timeMs) <= frameSlop;
  });

  const tooMany = () => {
    if (draft.marks.length < MAX_MARKS) return false;
    store.showToast(`At most ${MAX_MARKS} marks.`, true);
    return true;
  };

  const added = (next: MarkDraft, mark: DraftMark) => {
    save(next);
    setSelected(mark.id);
    setJustAdded(mark.id);
  };

  const create = (region: MarkRegion) => {
    if (video) {
      // A region on a frame its selected frame or segment mark has none for joins it.
      const existing = findMark(draft, selected);
      if (existing && existing.blob === current && !existing.region && existing.time && Math.abs(frameMs(existing.time) - timeMs) <= frameSlop) {
        save(updateMark(draft, { ...existing, region }));
        return;
      }
      if (tooMany()) return;
      added(...addMark(draft, { blob: current, note: "", time: { at: timeMs }, region }));
      return;
    }
    if (tooMany()) return;
    added(...addMark(draft, { blob: current, note: "", region }));
  };

  const addFrameMark = () => {
    if (tooMany()) return;
    added(...addMark(draft, { blob: current, note: "", time: { at: timeMs } }));
  };

  const addSegment = (from: number) => {
    const [a, b] = [Math.round(Math.min(from, time) * 1000), Math.round(Math.max(from, time) * 1000)];
    setPendingIn(undefined);
    if (b <= a) return store.showToast("Move to another time to end the segment.", true);
    if (tooMany()) return;
    added(...addMark(draft, { blob: current, note: "", time: { start: a, end: b } }));
  };

  const setSegment = (id: string, startMs: number, endMs: number) => {
    const mark = findMark(draft, id);
    if (!mark) return;
    if (endMs <= startMs) return store.showToast("A segment must end after it starts.", true);
    save(updateMark(draft, { ...mark, time: { start: startMs, end: endMs } }));
  };

  const remove = (id: string) => {
    const mark = findMark(draft, id);
    const next = removeMark(draft, id);
    save(next);
    if (mark?.voice) store.marks.releaseClips([mark.voice]);
    if (selected === id) setSelected(undefined);
  };

  const jump = (mark: DraftMark) => {
    setSelected(mark.id);
    if (mark.blob !== current) setCurrent(mark.blob);
    if (mark.time) {
      const at = frameMs(mark.time) / 1000;
      if (mark.blob === current) seek(at);
      else setTimes((all) => ({ ...all, [mark.blob]: at }));
    }
  };

  const setVoice = (id: string, clip: VoiceClip | undefined) => {
    const mark = findMark(draft, id);
    if (!mark) return;
    const old = mark.voice;
    save(updateMark(draft, { ...mark, voice: clip }));
    if (old) store.marks.releaseClips([old]);
  };

  const close = () => {
    stopLive();
    store.marks.setDraft(group, draft);
    onClose();
  };

  // Leaving the editor or switching item stops its player.
  const switchTo = (id: string) => {
    if (id === current) return;
    stopLive();
    setSelected(undefined);
    setPendingIn(undefined);
    setFrameProblem(undefined);
    setCurrent(id);
  };

  // MARK: Sending

  const send = async () => {
    const mediaBlobs = items.map((i) => i.blob);
    const found = draftProblem(draft, mediaBlobs, cueTable(mediaBlobs, store.subtitles.cues)) ?? voiceProblem(draft, voiceLimit);
    if (found) return setProblem(found);
    setSending(true);
    setProblem(undefined);
    try {
      const prepared: { data: globalThis.Blob; numbers: number[] }[] = [];
      for (const pic of markPictures(draft)) {
        const base = await baseImage(pic);
        if (!base) return setProblem(`The picture for mark ${pic.numbers.join(", ")} can't be read. Try again, or move that mark to another frame.`);
        try {
          prepared.push({ data: await markedJpeg(base, draft.marks.filter((m) => pic.numbers.includes(m.number))), numbers: pic.numbers });
        } catch {
          return setProblem("A marked picture couldn't be made.");
        }
      }
      const marked: Wire.BlobRef[] = [];
      for (const mark of draft.marks) {
        const blob = items.find((i) => i.blob.id === mark.blob)?.blob;
        if (blob && !marked.some((b) => b.id === blob.id)) marked.push(wireBlob(blob));
      }
      // The draft and its recordings stay until the agent accepts the send.
      store.marks.setDraft(group, draft);
      const ok = await store.marks.post({ draft: group, topic: draft.topic, replyTo, text: draft.text, marks: draft.marks, marked, ...(draft.replyVoice ? { replyVoice: draft.replyVoice } : {}) }, prepared);
      if (!ok) return setProblem("A recording is no longer in this browser. Record it again.");
      onClose();
    } finally {
      setSending(false);
    }
  };

  // MARK: Keys

  // The editor takes the keys while it is open, before the viewer under it sees them.
  useEffect(() => {
    const keys = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (isTyping(event.target)) {
        if (event.key === "Escape") {
          (event.target as HTMLElement).blur();
          event.preventDefault();
        }
        return;
      }
      // What the viewer would do with them is the editor's now, or nothing.
      if (VIEWER_KEYS.has(event.key)) event.preventDefault();
      if (event.key === "Escape") close();
      else if ((event.key === "Delete" || event.key === "Backspace") && selected) remove(selected);
      else if (!composing && !event.ctrlKey && !event.metaKey && !event.altKey) {
        const picked = TOOLS.find((t) => t.key === event.key.toLowerCase());
        if (picked && !audio) setTool(picked.tool);
        else if (timed && event.key === " ") {
          event.preventDefault();
          if (player.live) void settle();
          else play();
        } else if (timed && event.key === "ArrowLeft") onFrame(() => step(-1));
        else if (timed && event.key === "ArrowRight") onFrame(() => step(1));
        else return;
      } else return;
      event.preventDefault();
    };
    window.addEventListener("keydown", keys, true);
    return () => window.removeEventListener("keydown", keys, true);
  });

  const selectedMark = findMark(draft, selected);
  const state: MarkEditorState = { item, draft, update: save, selected, select: setSelected, media, time, timeMs, playing: player.live, seek, onFrame, stop: stopLive };
  const Stage = editorParts.stage;
  const Panel = editorParts.panel;
  const Tools = editorParts.tools;
  const pictureCount = markPictures(draft).length;

  return createPortal(
    <MarkEditorContext.Provider value={state}>
      <div className="mark-editor" role="dialog" aria-modal="true" aria-label="Marks">
        <header className="mark-editor__bar">
          <button type="button" className="btn btn--ghost btn--md" onClick={close} data-testid="marks-close">
            Close
          </button>
          <h2 className="mark-editor__title">Marks</h2>
          <button
            type="button"
            className={cx("btn btn--md", composing ? "btn--secondary" : "btn--primary")}
            disabled={!draft.marks.length}
            data-testid="marks-send"
            onClick={() => {
              stopLive();
              setSelected(undefined);
              setProblem(undefined);
              setComposing(!composing);
            }}
          >
            {composing ? "Edit" : "Send"}
          </button>
        </header>
        {items.length > 1 && (
          <div className="mark-editor__strip" role="tablist" aria-label="Media">
            {items.map((i, index) => (
              <StripThumb key={i.blob.id} item={i} index={index} count={marksOn(draft, i.blob.id).length} current={i.blob.id === current} picture={pictures.get(i.blob.id) ?? strips[i.blob.id]?.[0]} onClick={() => switchTo(i.blob.id)} />
            ))}
          </div>
        )}
        <div className="mark-editor__main">
          {audio ? (
            <AudioStage name={item.blob.fileName ?? "Audio"} peaks={waves[current]} time={time} duration={duration} playing={player.live} marks={marksOn(draft, current)} selected={selected} />
          ) : (
            <MarkCanvas
              picture={video && (scrubbing || player.live) ? undefined : picture}
              aspect={item.blob.width && item.blob.height ? item.blob.width / item.blob.height : 16 / 9}
              marks={shown}
              selected={selected}
              tool={tool}
              // Marks go only on the exact frame.
              disabled={!picture || player.live || scrubbing}
              onCreate={create}
              onSelect={setSelected}
              onChange={(id, region) => {
                const mark = findMark(draft, id);
                if (mark) save(updateMark(draft, { ...mark, region }));
              }}
            >
              {video && (
                <video
                  ref={media}
                  className={cx("mark-stage__live", (player.live || scrubbing || !picture) && "is-shown")}
                  src={player.blob === current ? player.url : undefined}
                  muted
                  playsInline
                  preload="auto"
                  crossOrigin="anonymous"
                  onLoadedMetadata={onLoaded}
                  onError={onError}
                  onEnded={() => void settle()}
                  onPointerDown={(event) => {
                    // A touch on the playing picture pauses it on the frame shown, to mark it.
                    if (!player.live) return;
                    event.stopPropagation();
                    void settle();
                  }}
                  aria-label={player.live ? "Playing video" : undefined}
                  data-testid={player.live ? "marks-playing" : undefined}
                />
              )}
              {Stage && <Stage />}
              {video && player.live && (
                <button type="button" className="mark-stage__mute" onPointerDown={(e) => e.stopPropagation()} onClick={() => setPlayer((p) => ((media.current!.muted = !p.soundOff), { ...p, soundOff: !p.soundOff }))} aria-label={player.soundOff ? "Unmute" : "Mute"} data-testid="marks-mute">
                  {player.soundOff ? <VolumeX size={16} /> : <Volume2 size={16} />}
                </button>
              )}
              {(frameProblem || player.failed) && video && <span className="mark-stage__problem">{player.failed ?? frameProblem}</span>}
              {!picture && !player.live && !scrubbing && !player.failed && !(video && media.current && media.current.readyState >= 2) && (
                <span className="mark-stage__loading">
                  <Spinner />
                </span>
              )}
            </MarkCanvas>
          )}
          {/* A sound plays through the same kind of player, unseen. */}
          {audio && <video ref={media} className="mark-editor__sound" src={player.blob === current ? player.url : undefined} preload="auto" playsInline onLoadedMetadata={onLoaded} onError={onError} onEnded={() => void settle()} />}
        </div>
        {composing ? (
          <SendPanel
            draft={draft}
            pictures={pictureCount}
            sending={sending}
            problem={problem}
            transcription={transcription}
            voiceLeft={voiceSecondsLeft(draft, voiceLimit)}
            onText={(text) => save({ ...draft, text })}
            onVoice={(clip) => {
              const old = draft.replyVoice;
              save({ ...draft, replyVoice: clip });
              if (old) store.marks.releaseClips([old]);
            }}
            onSend={() => void send()}
          />
        ) : (
          <div className="mark-editor__panel">
            {timed && (
              <div className="mark-editor__controls">
                <div className="mark-editor__timeline">
                  <button type="button" className="mark-play" onClick={() => (player.live ? void settle() : play())} disabled={!player.url} aria-label={player.live ? "Pause" : "Play"} data-testid="marks-play">
                    {player.live ? <Pause size={20} /> : <Play size={20} />}
                  </button>
                  <Scrubber
                    duration={duration}
                    time={time}
                    frames={strips[current]}
                    peaks={audio ? waves[current] : undefined}
                    markers={markers(marksOn(draft, current), selected)}
                    pendingStart={pendingIn}
                    onBegin={() => {
                      stopLive();
                      setScrubbing(true);
                      setLiveTime(times[current] ?? 0);
                    }}
                    onMove={(seconds) => {
                      const at = clamped(seconds);
                      setLiveTime(at);
                      if (media.current) media.current.currentTime = at;
                    }}
                    onEnd={(seconds) => {
                      setScrubbing(false);
                      seek(seconds);
                    }}
                    onMarker={(marker) => {
                      setSelected(marker.id);
                      seek(marker.start);
                    }}
                  />
                </div>
                {/* A cue mark keeps its cue's own times. */}
                {selectedMark?.time && "start" in selectedMark.time && !selectedMark.cue && (
                  <div className="mark-editor__tools mark-editor__segment">
                    <span>
                      Segment {selectedMark.number}: {markTime(selectedMark.time.start)}–{markTime(selectedMark.time.end)}
                    </span>
                    <button type="button" className="btn btn--secondary btn--sm" onClick={() => onFrame(() => "start" in selectedMark.time! && setSegment(selectedMark.id, timeMs, selectedMark.time.end))}>
                      In Here
                    </button>
                    <button type="button" className="btn btn--secondary btn--sm" onClick={() => onFrame(() => "start" in selectedMark.time! && setSegment(selectedMark.id, selectedMark.time.start, timeMs))}>
                      Out Here
                    </button>
                  </div>
                )}
              </div>
            )}
            <div className="mark-editor__tools">
              {timed && (
                <span className="mark-editor__steps">
                  <RepeatButton label={audio ? "Back a tenth" : "Previous frame"} testid="marks-back" onStep={() => onFrame(() => step(-1))}>
                    <ChevronLeft size={16} />
                  </RepeatButton>
                  <span className="mark-editor__time num" data-testid="marks-time">
                    {markTime(timeMs)}
                  </span>
                  <RepeatButton label={audio ? "Forward a tenth" : "Next frame"} testid="marks-forward" onStep={() => onFrame(() => step(1))}>
                    <ChevronRight size={16} />
                  </RepeatButton>
                </span>
              )}
              {/* A sound has no picture to draw on. */}
              {!audio && (
                <div className="segmented" role="radiogroup" aria-label="Tool" data-testid="marks-tool">
                  {TOOLS.map((t) => (
                    <button key={t.tool} type="button" role="radio" aria-checked={tool === t.tool} className={cx("segmented__option", tool === t.tool && "is-on")} onClick={() => setTool(t.tool)} title={`${t.label} (${t.key.toUpperCase()})`}>
                      {t.label}
                    </button>
                  ))}
                </div>
              )}
              {Tools && <Tools />}
              <span className="mark-editor__spacer" />
              {timed && (
                <>
                  <button type="button" className="btn btn--secondary btn--sm" onClick={() => onFrame(addFrameMark)} data-testid="marks-frame">
                    {audio ? "Time" : "Frame"}
                  </button>
                  {pendingIn !== undefined ? (
                    <>
                      <button type="button" className="btn btn--secondary btn--sm" onClick={() => onFrame(() => addSegment(pendingIn))} data-testid="marks-out">
                        Out
                      </button>
                      <button type="button" className="icon-button" onClick={() => setPendingIn(undefined)} aria-label="Cancel segment">
                        <X size={15} />
                      </button>
                    </>
                  ) : (
                    <button type="button" className="btn btn--secondary btn--sm" onClick={() => onFrame(() => setPendingIn(time))} data-testid="marks-in">
                      In
                    </button>
                  )}
                </>
              )}
              {selectedMark && (
                <button type="button" className="icon-button icon-button--danger" onClick={() => remove(selectedMark.id)} aria-label="Delete mark" title="Delete mark" data-testid="marks-delete">
                  <Trash2 size={16} />
                </button>
              )}
            </div>
            {selectedMark ? (
              <NoteField
                key={selectedMark.id}
                mark={selectedMark}
                field={note}
                autoFocus={justAdded === selectedMark.id}
                transcription={transcription}
                voiceLeft={voiceSecondsLeft(draft, voiceLimit, selectedMark.voice)}
                onNote={(text) => save(updateMark(draft, { ...selectedMark, note: fitted(text) }))}
                onVoice={(clip) => setVoice(selectedMark.id, clip)}
              />
            ) : (
              <p className="mark-editor__hint">
                {draft.marks.length
                  ? "Select a mark to write its note."
                  : audio
                    ? "Add a time, or an In and Out segment, then its note."
                    : video
                      ? "Draw on the frame, or add a frame or an In and Out segment."
                      : "Draw a box or a highlight on the photo."}
              </p>
            )}
            {Panel && <Panel />}
            <ol className="mark-list" aria-label="Marks">
              {draft.marks.map((mark) => (
                <MarkRow key={mark.id} mark={mark} selected={mark.id === selected} media={items.length > 1 ? items.findIndex((i) => i.blob.id === mark.blob) + 1 : undefined} onClick={() => onFrame(() => jump(mark))} onDelete={() => remove(mark.id)} />
              ))}
            </ol>
          </div>
        )}
      </div>
    </MarkEditorContext.Provider>,
    document.body,
  );
}

/** The open chat, which a gallery's media belongs to. */
function openTopic(): string | undefined {
  const route = store.route;
  return route.kind === "topic" ? route.topic : undefined;
}

/** "Mark", or "Marks (n)" with a draft, for a viewer's photo, video, or sound; nothing where it can't be marked. */
export function MarkButton({ blob, topic, time, onOpen, className, compact }: { blob: string; topic?: string; time?: number | (() => number | undefined); onOpen?: () => void; className?: string; compact?: boolean }) {
  // The time is read once `onOpen` has run, as after pausing a player.
  const go = () => {
    onOpen?.();
    openMarks(where, blob, typeof time === "function" ? time() : time);
  };
  const where = topic ?? openTopic();
  // A primitive per render, as the store's snapshot must be: the reply's key, or none.
  const group = useApp(() => markableItems(where, blob)?.[0].group);
  const count = useApp((s) => (group ? (s.marks.draft(group)?.marks.length ?? 0) : 0));
  if (!group) return null;
  if (compact) {
    return (
      <button type="button" className={cx("icon-button", className)} aria-label={count > 0 ? `Marks (${count})` : "Mark"} title={count > 0 ? `Marks (${count})` : "Mark"} data-testid={`audio-mark-${blob}`} onClick={go}>
        <Highlighter size={15} />
      </button>
    );
  }
  return (
    <button
      type="button"
      className={cx("btn btn--ghost btn--md", className)}
      data-testid="viewer-mark"
      onClick={go}
    >
      <Highlighter size={16} aria-hidden />
      {count > 0 ? `Marks (${count})` : "Mark"}
    </button>
  );
}
