// Files, the same wherever they show: one by its path, its name, then the folder it is in; and the lines of its code.
import type { CSSProperties, ReactNode } from "react";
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

/** How far a line is indented, in characters: what it wraps onto lines up beneath its first word. */
function indentOf(line: string): number {
  let at = 0;
  for (let i = 0; i < line.length && at < 40; i++) {
    if (line[i] === " ") at++;
    else if (line[i] === "\t") at += 4 - (at % 4);
    else break;
  }
  return at;
}

/** A line of code, its first word held to its indent and to the sign before it, if any: one too long for the line
    breaks inside, and leaves no empty line above it (`.code-lead`). */
export function CodeText({ text, sign }: { text: string; sign?: ReactNode }) {
  const from = text.length - text.trimStart().length;
  return (
    <>
      <span className="code-lead">
        {sign}
        {text.slice(0, from)}
      </span>
      {text.slice(from)}
    </>
  );
}

/** A line of a change under its sign: "+", "-", or neither. */
export function CodeLine({ op, text }: { op: string; text: string }) {
  const sign = (
    <span className="ui-line__sign" aria-hidden>
      {op === "-" ? "−" : op === "+" ? "+" : " "}
    </span>
  );
  return (
    <span className="ui-line__code" style={{ "--in": indentOf(text) } as CSSProperties}>
      <CodeText text={text} sign={sign} />
    </span>
  );
}
