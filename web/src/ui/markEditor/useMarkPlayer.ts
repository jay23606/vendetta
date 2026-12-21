// Media loading, video frame extraction, audio waveform decoding, and playback control for MarkEditor.
import { useCallback, useEffect, useRef, useState } from "react";
import { type MarkDraft, type MarkPicture, type MediaItem, VideoFrames, frameMs, isAudioFile, isImage, isVideo } from "../../kit/marks";
import { store } from "../../model/store";
import { loadImage } from "../markDrawing";
import { grabFrames, seekExact, spoiledSource, still, videoSource } from "../markFrames";
import { peaksOf } from "../MarkTimeline";
import { claimSound } from "../Media";
import { frameRate } from "./context";

export function useMarkPlayer({
  items,
  current,
  start,
  startTime,
  draft,
  noteRef,
}: {
  items: MediaItem[];
  current: string;
  start: string;
  startTime: number;
  draft: MarkDraft;
  noteRef: React.RefObject<HTMLTextAreaElement | null>;
}) {
  const [pictures, setPictures] = useState(() => new Map<string, CanvasImageSource>());
  const [times, setTimes] = useState<Record<string, number>>(() => Object.fromEntries(items.filter((i) => !isImage(i.blob)).map((i) => [i.blob.id, i.blob.id === start ? startTime : 0])));
  const [frameProblem, setFrameProblem] = useState<string>();
  const [strips, setStrips] = useState<Record<string, HTMLCanvasElement[]>>({});
  const [waves, setWaves] = useState<Record<string, number[]>>({});
  const [player, setPlayer] = useState<{ blob?: string; url?: string; duration: number; live: boolean; playing: boolean; soundOff: boolean; failed?: string }>({ duration: 0, live: false, playing: false, soundOff: false });
  const [scrubbing, setScrubbing] = useState(false);
  const [liveTime, setLiveTime] = useState(0);
  const media = useRef<HTMLVideoElement>(null);
  const reading = useRef(0);

  const item = items.find((i) => i.blob.id === current)!;
  const video = isVideo(item.blob);
  const audio = isAudioFile(item.blob);
  const timed = video || audio;
  const fps = audio ? 10 : frameRate(item.blob);
  const time = player.live || scrubbing ? liveTime : (times[current] ?? 0);
  const timeMs = Math.round(time * 1000);
  const frameSlop = Math.floor(1000 / fps / 2) + 1;
  const key = video ? `${current}@${timeMs}` : current;
  const picture = pictures.get(key);
  const duration = player.blob === current ? player.duration : (item.blob.durationMs ?? 0) / 1000;

  /** A time the editor can show an exact frame at. */
  const clamped = useCallback((seconds: number) => VideoFrames.clamp(seconds, player.blob === current ? player.duration : 0, item.blob.durationMs, fps), [player.blob, player.duration, current, item.blob.durationMs, fps]);

  // A photo's bytes, once.
  useEffect(() => {
    if (!isImage(item.blob) || pictures.has(current)) return;
    let alive = true;
    void (async () => {
      const url = await store.blobUrl(current);
      const image = url ? await loadImage(url).catch(() => undefined) : undefined;
      if (alive && image) setPictures((p) => new Map(p).set(current, image));
    })();
    return () => {
      alive = false;
    };
  }, [current, item.blob, pictures]);

  /** Reads the exact frame where the editor stands, falling back a few frames before. */
  const showFrame = useCallback(
    async (at: number, blob = current) => {
      const el = media.current;
      if (!el || !isVideo(items.find((i) => i.blob.id === blob)!.blob)) return;
      const k = `${blob}@${Math.round(at * 1000)}`;
      if (pictures.has(k)) return setFrameProblem(undefined);
      const token = ++reading.current;
      const frame = 1 / Math.max(fps, 1);
      for (let attempt = 0; attempt <= 3; attempt++) {
        const t = Math.max(0, at - attempt * frame);
        const sought = await seekExact(el, t);
        // A later read took over: this one stops, rather than seek the shared element to earlier frames.
        if (token !== reading.current) return;
        if (!sought) continue;
        const image = still(el);
        if (!image) continue;
        setFrameProblem(undefined);
        const shown = Math.round(t * 1000);
        // A frame read just before the one asked is where the editor stands.
        if (attempt > 0) setTimes((all) => ({ ...all, [blob]: t }));
        setPictures((p) => {
          // Few frames stay: the one shown and those marked.
          const keep = new Set(draft.marks.flatMap((m) => (m.time ? [`${m.blob}@${frameMs(m.time)}`] : [])));
          const next = new Map([...p].filter(([name]) => !name.includes("@") || keep.has(name) || name === k));
          return next.set(`${blob}@${shown}`, image);
        });
        return;
      }
      if (token === reading.current) setFrameProblem("This frame can't be read. Step back a frame.");
    },
    [current, items, pictures, fps, draft.marks],
  );

  // Only the video or sound shown has a player; silent until Play.
  useEffect(() => {
    if (!timed) return;
    let alive = true;
    setPlayer({ blob: current, duration: (item.blob.durationMs ?? 0) / 1000, live: false, playing: false, soundOff: false });
    void (async () => {
      const source = await videoSource(item.blob);
      if (!alive) return;
      if (typeof source !== "string") {
        setPlayer((p) => ({ ...p, failed: source ? "No longer available" : "Couldn't load. Check the connection." }));
        return;
      }
      setPlayer((p) => ({ ...p, url: source }));
    })();
    return () => {
      alive = false;
      reading.current++;
      media.current?.pause();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [current]);

  // Once loaded: its length, its exact frame, and its strip or waveform.
  const onLoaded = () => {
    const el = media.current;
    if (!el || player.blob !== current) return;
    const length = Number.isFinite(el.duration) ? el.duration : 0;
    setPlayer((p) => ({ ...p, duration: length }));
    const at = VideoFrames.clamp(times[current] ?? 0, length, item.blob.durationMs, fps);
    setTimes((all) => ({ ...all, [current]: at }));
    if (video) void showFrame(at);
    const url = player.url!;
    const blob = current;
    if (video && !strips[blob] && length > 0) {
      void grabFrames(url, Array.from({ length: 12 }, (_, i) => Math.round(((length * (i + 0.5)) / 12) * 1000)), 160).then((frames) => {
        if (frames.every(Boolean)) setStrips((s) => ({ ...s, [blob]: frames as HTMLCanvasElement[] }));
      });
    }
    if (audio && !waves[blob]) {
      void (async () => {
        try {
          const bytes = await (await fetch(url)).arrayBuffer();
          const context = new OfflineAudioContext(1, 1, 44_100);
          const peaks = peaksOf(await context.decodeAudioData(bytes));
          setWaves((w) => ({ ...w, [blob]: peaks }));
        } catch {
          // A plain line until there is a waveform.
        }
      })();
    }
  };

  /** The player's source failed: a fresh URL once, then it says so. */
  const retried = useRef<string | undefined>(undefined);
  const onError = () => {
    const url = player.url;
    if (!url || player.blob !== current) return;
    if (retried.current === current) return setPlayer((p) => ({ ...p, failed: audio ? "This audio file can't be played." : "This video can't be played." }));
    retried.current = current;
    spoiledSource(item.blob, url);
    const blob = current;
    void videoSource(item.blob, true).then((source) => {
      if (blob !== current) return;
      if (typeof source === "string") setPlayer((p) => ({ ...p, url: source }));
      else setPlayer((p) => ({ ...p, failed: source ? "No longer available" : "Couldn't load. Check the connection." }));
    });
  };

  // While it plays, the play head follows it.
  useEffect(() => {
    if (!player.live) return;
    let frame = 0;
    const follow = () => {
      if (media.current) setLiveTime(media.current.currentTime);
      frame = requestAnimationFrame(follow);
    };
    frame = requestAnimationFrame(follow);
    return () => cancelAnimationFrame(frame);
  }, [player.live]);

  /** Plays from where the owner stands; from the start once on the last frame. */
  const play = () => {
    const el = media.current;
    if (!el || !player.url) return;
    noteRef.current?.blur();
    reading.current++;
    const from = VideoFrames.playStart(times[current] ?? 0, player.duration, item.blob.durationMs, fps);
    el.currentTime = from;
    el.muted = player.soundOff;
    setLiveTime(from);
    // One sound at a time across the app.
    claimSound(el);
    void el.play().catch(() => setPlayer((p) => ({ ...p, live: false, playing: false })));
    setPlayer((p) => ({ ...p, live: true, playing: true }));
  };

  /** Pauses on the frame shown and reads it exactly: the picture marks go on. */
  const settle = useCallback(async () => {
    const el = media.current;
    if (!el) return;
    el.pause();
    el.muted = true;
    const at = VideoFrames.paused(el.currentTime, player.duration, item.blob.durationMs, fps);
    setTimes((all) => ({ ...all, [current]: at }));
    setPlayer((p) => ({ ...p, live: false, playing: false }));
    if (video) await showFrame(at);
  }, [player.duration, item.blob.durationMs, fps, current, video, showFrame]);

  /** Pauses at once where it stands, for what moves the time itself. */
  const stopLive = useCallback(() => {
    const el = media.current;
    if (!el || !player.live) return;
    el.pause();
    el.muted = true;
    setTimes((all) => ({ ...all, [current]: clamped(el.currentTime) }));
    setPlayer((p) => ({ ...p, live: false, playing: false }));
  }, [player.live, current, clamped]);

  /** What places or edits a mark at the time shown: while playing, it pauses first and waits for the exact frame. */
  const onFrame = useCallback(
    (action: () => void) => {
      if (!player.live) return action();
      const id = current;
      void settle().then(() => id === current && action());
    },
    [player.live, current, settle],
  );

  const seek = useCallback(
    (seconds: number) => {
      stopLive();
      const at = clamped(seconds);
      setTimes((all) => ({ ...all, [current]: at }));
      if (audio && media.current) media.current.currentTime = at;
      if (video) void showFrame(at);
    },
    [stopLive, clamped, current, audio, video, showFrame],
  );

  const step = (frames: number) => {
    const next = VideoFrames.middle(VideoFrames.index(time, fps) + frames, fps);
    seek(next);
  };

  const baseImage = async (pic: MarkPicture): Promise<CanvasImageSource | undefined> => {
    const blob = items.find((i) => i.blob.id === pic.blob)?.blob;
    if (!blob) return undefined;
    if (isVideo(blob)) {
      const k = `${blob.id}@${pic.timeMs ?? 0}`;
      const kept = pictures.get(k);
      if (kept) return kept;
      // A video not shown is read just for its frame.
      const source = await videoSource(blob);
      if (typeof source !== "string") return undefined;
      return (await grabFrames(source, [pic.timeMs ?? 0]))[0];
    }
    const kept = pictures.get(blob.id);
    if (kept) return kept;
    const url = await store.blobUrl(blob.id);
    return url ? await loadImage(url).catch(() => undefined) : undefined;
  };

  return {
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
  };
}
