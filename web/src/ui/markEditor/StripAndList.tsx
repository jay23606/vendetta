// Media strip thumbnails, mark list rows, and press-and-hold repeat button for MarkEditor.
import { Image as ImageIcon, Trash2, Video, Waves } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { type DraftMark, type MediaItem, isAudioFile, isImage, isVideo, markDuration, markSummary } from "../../kit/marks";
import { store } from "../../model/store";
import { cx } from "../common";
import { loadImage } from "../markDrawing";

/** One of the reply's items in the strip, with its marks' count. */
export function StripThumb({ item, index, count, current, picture, onClick }: { item: MediaItem; index: number; count: number; current: boolean; picture?: CanvasImageSource; onClick: () => void }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [thumb, setThumb] = useState<CanvasImageSource | undefined>(picture);
  useEffect(() => {
    if (picture) return setThumb(picture);
    if (!isImage(item.blob)) return;
    let alive = true;
    void store.blobUrl(item.blob.id).then((url) => {
      if (url) loadImage(url).then((image) => alive && setThumb(image), () => {});
    });
    return () => {
      alive = false;
    };
  }, [picture, item.blob]);
  useEffect(() => {
    const el = canvas.current;
    if (!el || !thumb) return;
    const scale = window.devicePixelRatio || 1;
    el.width = 48 * scale;
    el.height = 48 * scale;
    const ctx = el.getContext("2d")!;
    const source = thumb as HTMLImageElement & HTMLCanvasElement;
    const [w, h] = [source.naturalWidth || source.width, source.naturalHeight || source.height];
    const cover = Math.max(el.width / w, el.height / h);
    ctx.drawImage(thumb, (el.width - w * cover) / 2, (el.height - h * cover) / 2, w * cover, h * cover);
  }, [thumb]);
  const audio = isAudioFile(item.blob);
  const label = audio ? `Audio ${item.blob.fileName ?? ""}`.trim() : isVideo(item.blob) ? "Video" : "Photo";
  return (
    <button type="button" role="tab" aria-selected={current} className={cx("strip-thumb", audio && "strip-thumb--audio", current && "is-current")} onClick={onClick} aria-label={`${label} ${index + 1}`} title={item.blob.fileName} data-testid={`marks-item-${item.blob.id}`}>
      {audio ? (
        <>
          <Waves size={18} aria-hidden />
          {/* Audio files look alike: their names tell them apart. */}
          {item.blob.fileName && <span className="strip-thumb__name">{item.blob.fileName}</span>}
        </>
      ) : thumb ? (
        <canvas ref={canvas} aria-hidden />
      ) : isVideo(item.blob) ? (
        <Video size={16} aria-hidden />
      ) : (
        <ImageIcon size={16} aria-hidden />
      )}
      {count > 0 && <span className="strip-thumb__count">{count}</span>}
    </button>
  );
}

/** One mark in the list: its number, item, time and kind, and note. */
export function MarkRow({ mark, selected, media, onClick, onDelete }: { mark: DraftMark; selected: boolean; media?: number; onClick: () => void; onDelete: () => void }) {
  const details = [media ? `Item ${media}` : undefined, markSummary(mark), mark.voice ? `Spoken ${markDuration((mark.voice.duration ?? 0) * 1000)}` : undefined].filter(Boolean).join(" · ");
  return (
    <li className={cx("mark-row", selected && "is-selected")} data-testid={`mark-row-${mark.number}`}>
      <button type="button" className="mark-row__main" onClick={onClick}>
        <span className={cx("mark-badge", selected && "is-selected")}>{mark.number}</span>
        <span className="mark-row__text">
          {details && <span className="mark-row__details">{details}</span>}
          <span className={cx("mark-row__note", !mark.note && "is-empty")}>{mark.note || (mark.voice ? "Spoken note" : "No note")}</span>
        </span>
      </button>
      <button type="button" className="icon-button mark-row__delete" onClick={onDelete} aria-label={`Delete mark ${mark.number}`} title="Delete">
        <Trash2 size={14} />
      </button>
    </li>
  );
}

/** Once on press, then again and again after 0.4 s held. */
export function RepeatButton({ label, testid, onStep, children }: { label: string; testid: string; onStep: () => void; children: React.ReactNode }) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const stop = () => clearTimeout(timer.current);
  useEffect(() => stop, []);
  return (
    <button
      type="button"
      className="icon-button"
      aria-label={label}
      title={label}
      data-testid={testid}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        onStep();
        const again = () => {
          onStep();
          timer.current = setTimeout(again, 90);
        };
        timer.current = setTimeout(again, 400);
      }}
      onPointerUp={stop}
      onPointerLeave={stop}
      onPointerCancel={stop}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onStep();
        }
      }}
    >
      {children}
    </button>
  );
}
