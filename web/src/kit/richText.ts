// The composers' rich text: Markdown read into styled lines and written back, as the kit does it
// for both apps (crates/kit/src/rich_text.rs), and the editor's HTML for them. What is sent is always
// Markdown, as agents read it and the apps render it.
import { richInline, richInlineMarkdown, richParse, richWrite } from "./rust";

export type Mark = "b" | "i" | "s" | "code";

export interface Run {
  text: string;
  marks: Mark[];
  href?: string;
}

/** One line of the editor: a paragraph line, a quote line, a bullet, or a whole code block. */
export interface Line {
  kind: "p" | "quote" | "bullet" | "code";
  runs: Run[];
  /** A code block's fence language. */
  fence?: string;
}

const ORDER: Mark[] = ["b", "i", "s", "code"];
/** Each mark's bit in the kit's runs. */
const BITS: Record<Mark, number> = { b: 1, i: 2, s: 4, code: 8 };

const sameMarks = (a: Run, b: Run) => a.href === b.href && a.marks.length === b.marks.length && a.marks.every((m) => b.marks.includes(m));

/** Runs with neighbours of the same style joined and empty ones dropped. */
export function normalize(runs: Run[]): Run[] {
  const out: Run[] = [];
  for (const run of runs) {
    if (!run.text) continue;
    const marks = ORDER.filter((m) => run.marks.includes(m));
    const next: Run = run.href ? { text: run.text, marks, href: run.href } : { text: run.text, marks };
    const last = out[out.length - 1];
    if (last && sameMarks(last, next)) last.text += next.text;
    else out.push(next);
  }
  return out;
}

// MARK: Markdown ↔ lines, in the kit

interface KitRun {
  text: string;
  style: number;
  link?: string;
}
interface KitParagraph {
  block: "plain" | "quote" | "bullet" | "code";
  runs: KitRun[];
  fence?: string;
}

const fromKit = (run: KitRun): Run => {
  const marks = ORDER.filter((m) => run.style & BITS[m]);
  return run.link ? { text: run.text, marks, href: run.link } : { text: run.text, marks };
};
const toKit = (run: Run): KitRun => ({ text: run.text, style: run.marks.reduce((bits, m) => bits | BITS[m], 0), ...(run.href ? { link: run.href } : {}) });

/** One line's inline Markdown as styled runs: code spans, links, bold, italic, and strikethrough. */
export function parseInline(text: string): Run[] {
  return (JSON.parse(richInline(text)) as KitRun[]).map(fromKit);
}

/** Markdown as the editor's lines: fenced code (one line per block), `> ` quotes, `- ` `* ` `+ ` `• ` bullets, and paragraph lines. */
export function parseMarkdown(markdown: string): Line[] {
  const out: Line[] = [];
  let code: string[] | undefined;
  for (const p of JSON.parse(richParse(markdown)) as KitParagraph[]) {
    const text = p.runs.map((r) => r.text).join("");
    // A code block's lines are one of the editor's; the kit marks each block's first line with its fence.
    if (p.block === "code" && code && p.fence === undefined) {
      code.push(text);
      out[out.length - 1].runs = normalize([{ text: code.join("\n"), marks: [] }]);
      continue;
    }
    code = undefined;
    if (p.block === "code") {
      code = [text];
      out.push({ kind: "code", runs: normalize([{ text, marks: [] }]), ...(p.fence ? { fence: p.fence } : {}) });
      continue;
    }
    out.push({ kind: p.block === "plain" ? "p" : p.block, runs: p.runs.map(fromKit) });
  }
  return out;
}

/** One line's runs as inline Markdown; a style's spaces at its ends go outside its markers, where Markdown reads them. */
export function writeInline(runs: Run[]): string {
  return richInlineMarkdown(JSON.stringify(normalize(runs).map(toKit)));
}

export function writeMarkdown(lines: Line[]): string {
  const paragraphs: KitParagraph[] = lines.flatMap((line): KitParagraph[] => {
    if (line.kind !== "code") return [{ block: line.kind === "p" ? "plain" : line.kind, runs: normalize(line.runs).map(toKit) }];
    return line.runs
      .map((r) => r.text)
      .join("")
      .split("\n")
      // Each block's first line carries its fence, empty without a language, so blocks in a row stay apart.
      .map((text, i) => ({ block: "code", runs: text ? [{ text, style: 0 }] : [], ...(i === 0 ? { fence: line.fence ?? "" } : {}) }));
  });
  return richWrite(JSON.stringify(paragraphs));
}

// MARK: Lines → HTML

const escape = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** A message's own photo as the text names it, `@Photo N`: a chip in the editor, read back as its text. */
const PHOTO_REF = /(?<![\w@])@Photo [1-9]\d*(?!\d)/g;

export const photoChip = (name: string) => `<span class="photo-ref" contenteditable="false">${escape(name)}</span>`;

function runHtml(run: Run): string {
  let html = escape(run.text);
  if (!run.href && !run.marks.includes("code")) html = html.replace(PHOTO_REF, photoChip);
  if (run.marks.includes("code")) html = `<code>${html}</code>`;
  if (run.marks.includes("s")) html = `<s>${html}</s>`;
  if (run.marks.includes("i")) html = `<em>${html}</em>`;
  if (run.marks.includes("b")) html = `<strong>${html}</strong>`;
  if (run.href) html = `<a href="${escape(run.href)}">${html}</a>`;
  return html;
}

const lineHtml = (runs: Run[]) => runs.map(runHtml).join("") || "<br>";

/** The editor's HTML for lines: quotes and bullets grouped, each line a block of its own. */
export function linesHtml(lines: Line[]): string {
  let out = "";
  for (let i = 0; i < lines.length; ) {
    const kind = lines[i].kind;
    let j = i;
    while (j < lines.length && lines[j].kind === kind && kind !== "code" && kind !== "p") j++;
    if (kind === "code") {
      out += `<pre>${escape(lines[i].runs.map((r) => r.text).join("")) || "<br>"}</pre>`;
      i++;
    } else if (kind === "p") {
      out += `<div>${lineHtml(lines[i].runs)}</div>`;
      i++;
    } else if (kind === "quote") {
      out += `<blockquote>${lines.slice(i, j).map((l) => `<div>${lineHtml(l.runs)}</div>`).join("")}</blockquote>`;
      i = j;
    } else {
      out += `<ul>${lines.slice(i, j).map((l) => `<li>${lineHtml(l.runs)}</li>`).join("")}</ul>`;
      i = j;
    }
  }
  return out;
}

export const markdownHtml = (markdown: string) => (markdown ? linesHtml(parseMarkdown(markdown)) : "");

// MARK: DOM → lines

const BLOCKS = new Set(["DIV", "P", "LI", "BLOCKQUOTE", "UL", "OL", "PRE", "H1", "H2", "H3", "H4", "H5", "H6"]);

function marksOf(el: Element, marks: Mark[]): Mark[] {
  const add = new Set(marks);
  const tag = el.tagName;
  const style = (el as HTMLElement).style;
  if (tag === "B" || tag === "STRONG" || (style && (style.fontWeight === "bold" || Number(style.fontWeight) >= 600))) add.add("b");
  if (tag === "I" || tag === "EM" || style?.fontStyle === "italic") add.add("i");
  if (tag === "S" || tag === "STRIKE" || tag === "DEL" || style?.textDecoration?.includes("line-through")) add.add("s");
  if (tag === "CODE" || tag === "KBD" || tag === "TT") add.add("code");
  return ORDER.filter((m) => add.has(m));
}

/**
 * The editor's content as lines. Browsers write it as `div`s, `br`s, `blockquote`, lists, and
 * `pre`, with bold as `b` or a styled `span`: each block or line break starts a line of the kind
 * it sits in, and an empty last `br` of a block is only its height.
 */
export function readLines(root: Node): Line[] {
  const lines: Line[] = [];
  let current: Line | null = null;
  const open = (kind: Line["kind"]) => {
    current = { kind, runs: [] };
    lines.push(current);
    return current;
  };
  const end = () => {
    current = null;
  };
  const walk = (node: Node, kind: Line["kind"], marks: Mark[], href?: string) => {
    if (node.nodeType === 3) {
      const text = (node.textContent ?? "").replace(/​/g, "").replace(/ /g, " ");
      if (!text) return;
      (current ?? open(kind)).runs.push(href ? { text, marks, href } : { text, marks });
      return;
    }
    if (node.nodeType !== 1) return;
    const el = node as Element;
    const tag = el.tagName;
    if (tag === "BR") {
      // A line break starts the next line; the last one in a block only gives it height.
      const last = !el.nextSibling || (el.nextSibling.nodeType === 1 && BLOCKS.has((el.nextSibling as Element).tagName));
      if (!current) open(kind);
      if (!last) open(kind);
      else end();
      return;
    }
    if (tag === "PRE") {
      end();
      const text = codeText(el);
      lines.push({ kind: "code", runs: text ? [{ text, marks: [] }] : [] });
      end();
      return;
    }
    if (BLOCKS.has(tag)) {
      const inner: Line["kind"] = tag === "BLOCKQUOTE" ? "quote" : tag === "LI" ? "bullet" : kind;
      end();
      if (tag === "LI" || ((tag === "DIV" || tag === "P" || tag.startsWith("H")) && !hasBlock(el))) open(inner);
      for (const child of el.childNodes) walk(child, inner, marks, href);
      end();
      return;
    }
    const nextHref = tag === "A" ? (el.getAttribute("href") ?? href) : href;
    const nextMarks = marksOf(el, marks);
    for (const child of el.childNodes) walk(child, kind, nextMarks, nextHref);
  };
  for (const child of root.childNodes) walk(child, "p", []);
  // An emptied editor reads as nothing, not as one empty line.
  const out = lines.map((l) => ({ kind: l.kind, runs: normalize(l.runs) }));
  while (out.length && !out[out.length - 1].runs.length && out[out.length - 1].kind === "p") out.pop();
  return out;
}

const hasBlock = (el: Element) => [...el.children].some((c) => BLOCKS.has(c.tagName));

function codeText(el: Element): string {
  let out = "";
  const walk = (node: Node) => {
    if (node.nodeType === 3) out += node.textContent ?? "";
    else if (node.nodeType === 1) {
      const tag = (node as Element).tagName;
      if (tag === "BR") {
        if (node.nextSibling) out += "\n";
        return;
      }
      if ((tag === "DIV" || tag === "P") && out && !out.endsWith("\n")) out += "\n";
      node.childNodes.forEach(walk);
    }
  };
  el.childNodes.forEach(walk);
  return out.replace(/​/g, "").replace(/ /g, " ").replace(/\n$/, "");
}

// MARK: Changes over a selection

/** A place in the lines: a line, and an offset in its text (a code block's text includes its newlines). */
export interface Pos {
  line: number;
  offset: number;
}

export interface Edit {
  lines: Line[];
  start: Pos;
  end: Pos;
}

const lineText = (line: Line) => line.runs.map((r) => r.text).join("");

/** The lines with a run boundary at `pos`, and the index of the run that starts there. */
function splitAt(lines: Line[], pos: Pos): number {
  const runs = lines[pos.line].runs;
  let at = 0;
  for (let i = 0; i < runs.length; i++) {
    const end = at + runs[i].text.length;
    if (pos.offset === at) return i;
    if (pos.offset < end) {
      const run = runs[i];
      const cut = pos.offset - at;
      runs.splice(i, 1, { ...run, text: run.text.slice(0, cut) }, { ...run, text: run.text.slice(cut) });
      return i + 1;
    }
    at = end;
  }
  return runs.length;
}

/** Applies `change` to every run between `start` and `end`, across lines. */
function eachRun(edit: Edit, change: (runs: Run[]) => void) {
  const lines = edit.lines.map((l) => ({ kind: l.kind, runs: l.runs.map((r) => ({ ...r, marks: [...r.marks] })) }));
  const { start, end } = edit;
  const picked: Run[] = [];
  for (let n = start.line; n <= end.line; n++) {
    // The start splits first, so the end's run index counts that split.
    const from = n === start.line ? splitAt(lines, start) : 0;
    const to = n === end.line ? splitAt(lines, end) : lines[n].runs.length;
    picked.push(...lines[n].runs.slice(from, to));
  }
  change(picked);
  return { ...edit, lines: lines.map((l) => ({ kind: l.kind, runs: normalize(l.runs) })) };
}

/** Inline code over the selection: on, or off where all of it already is. */
export function toggleCode(edit: Edit): Edit {
  return eachRun(edit, (runs) => {
    const all = runs.length > 0 && runs.every((r) => r.marks.includes("code") || !r.text.trim());
    for (const r of runs) r.marks = all ? r.marks.filter((m) => m !== "code") : [...new Set([...r.marks, "code" as Mark])];
  });
}

/** A link over the selection, or none with an empty `href`. */
export function setLink(edit: Edit, href: string): Edit {
  return eachRun(edit, (runs) => {
    for (const r of runs) {
      if (href) r.href = href;
      else delete r.href;
    }
  });
}

/** Quote or bullet lines over the selection's lines: on, or back to paragraphs where all already are. */
export function toggleLines(edit: Edit, kind: "quote" | "bullet"): Edit {
  const { start, end } = edit;
  const span = edit.lines.slice(start.line, end.line + 1).filter((l) => l.kind !== "code");
  const all = span.length > 0 && span.every((l) => l.kind === kind);
  const lines = edit.lines.map((l, n) => (n < start.line || n > end.line || l.kind === "code" ? l : { kind: all ? ("p" as const) : kind, runs: l.runs }));
  return { ...edit, lines };
}

/** A code block of the selection's lines as plain text, or a code block's lines back as paragraphs. */
export function toggleCodeBlock(edit: Edit): Edit {
  const { start, end } = edit;
  const span = edit.lines.slice(start.line, end.line + 1);
  if (span.every((l) => l.kind === "code")) {
    const lines: Line[] = [];
    const map = (pos: Pos): Pos => {
      let line = 0;
      for (let n = 0; n < pos.line; n++) line += edit.lines[n].kind === "code" && n >= start.line ? lineText(edit.lines[n]).split("\n").length : 1;
      const head = lineText(edit.lines[pos.line]).slice(0, pos.offset).split("\n");
      return { line: line + head.length - 1, offset: head[head.length - 1].length };
    };
    edit.lines.forEach((l, n) => {
      if (n < start.line || n > end.line) lines.push(l);
      else for (const text of lineText(l).split("\n")) lines.push({ kind: "p", runs: text ? [{ text, marks: [] }] : [] });
    });
    return { lines, start: map(start), end: map(end) };
  }
  const texts = span.map(lineText);
  const before = (n: number) => texts.slice(0, n - start.line).reduce((sum, t) => sum + t.length + 1, 0);
  const code: Line = { kind: "code", runs: normalize([{ text: texts.join("\n"), marks: [] }]) };
  const lines = [...edit.lines.slice(0, start.line), code, ...edit.lines.slice(end.line + 1)];
  return { lines, start: { line: start.line, offset: before(start.line) + start.offset }, end: { line: start.line, offset: before(end.line) + end.offset } };
}

// MARK: Selection markers

/** Characters the editor puts at a selection's ends while it rewrites its content. */
export const START = "";
export const END = "";

/** The markers' places in lines read with them, and the lines without them. */
export function takeMarkers(lines: Line[]): Edit | undefined {
  let start: Pos | undefined;
  let end: Pos | undefined;
  const out = lines.map((line, n) => {
    let text = "";
    const runs = line.runs.map((run) => {
      let kept = "";
      for (const ch of run.text) {
        if (ch === START) start = { line: n, offset: text.length + kept.length };
        else if (ch === END) end = { line: n, offset: text.length + kept.length };
        else kept += ch;
      }
      text += kept;
      return { ...run, text: kept };
    });
    return { kind: line.kind, runs: normalize(runs) };
  });
  if (!start || !end) return undefined;
  return { lines: out, start, end };
}

/** The lines with the markers back at the edit's places, to find in the rendered HTML. */
export function putMarkers(edit: Edit): Line[] {
  const lines = edit.lines.map((l) => ({ kind: l.kind, runs: l.runs.map((r) => ({ ...r })) }));
  const put = (pos: Pos, ch: string) => {
    const line = lines[pos.line];
    if (!line) return;
    let at = 0;
    for (const run of line.runs) {
      if (pos.offset <= at + run.text.length) {
        run.text = run.text.slice(0, pos.offset - at) + ch + run.text.slice(pos.offset - at);
        return;
      }
      at += run.text.length;
    }
    line.runs.push({ text: ch, marks: [] });
  };
  // The end first, so the start's offset still counts the same characters.
  put(edit.end, END);
  put(edit.start, START);
  return lines;
}
