// A file by its path, the same wherever one is listed: its name, then the folder it is in.
import { cx } from "./controls";

/** A file's name in ink, its folder quiet after it; short of room the folder gives way first. */
export function FilePath({ path, className }: { path: string; className?: string }) {
  const cut = path.lastIndexOf("/");
  const folder = cut > 0 ? path.slice(0, cut) : "";
  return (
    <span className={cx("file-path", className)} title={path}>
      <span className="file-path__name">{path.slice(cut + 1)}</span>
      {folder && <span className="file-path__folder">{folder}</span>}
    </span>
  );
}
