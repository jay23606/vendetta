// Plugin UI's figures (docs/dev/plugin-ui.md, "Figures"): `meter`, `sparkline`, and `table`
// nodes as the kit reads them (`readOf`), and a sparkline's paths.

export interface Meter {
  title: string;
  /** 0 to 1. */
  value: number;
  text?: string;
  caption?: string;
  tone?: string;
  compact: boolean;
  /** What a screen reader says: its title and figure, else the percent. */
  spoken: string;
}

export interface Spark {
  title?: string;
  /** Each point's height, 0 to 1, oldest first; `null` a gap. */
  heights: (number | null)[];
  /** The line's unbroken runs, each its points' places. */
  runs: number[][];
  bars: boolean;
  text?: string;
  caption?: string;
  tone?: string;
}

/**
 * A line sparkline's paths in a `width` by `height` box: one line per run of points between
 * gaps, and under each its fill down to the bottom. A run of one point is a short level stroke
 * across its own step, so a lone reading still shows.
 */
export function sparkPaths(spark: Pick<Spark, "heights" | "runs">, width: number, height: number): { lines: string[]; fills: string[] } {
  const n = spark.heights.length;
  const lines: string[] = [];
  const fills: string[] = [];
  const step = n > 1 ? width / (n - 1) : width;
  const round = (v: number) => Math.round(v * 100) / 100;
  const x = (i: number) => (n > 1 ? i * step : width / 2);
  const y = (i: number) => round(height - (spark.heights[i] ?? 0) * height);
  for (const run of spark.runs) {
    if (!run.length) continue;
    let at: [number, number][] = run.map((i) => [x(i), y(i)]);
    if (at.length === 1) {
      const [px, v] = at[0];
      const half = n > 1 ? step / 2 : width / 2;
      at = [
        [Math.max(0, px - half), v],
        [Math.min(width, px + half), v],
      ];
    }
    const line = at.map(([px, v], i) => `${i ? "L" : "M"}${round(px)} ${v}`).join(" ");
    lines.push(line);
    fills.push(`${line} L${round(at[at.length - 1][0])} ${height} L${round(at[0][0])} ${height} Z`);
  }
  return { lines, fills };
}

export interface TableCell {
  text: string;
  tone?: string;
  mono: boolean;
  faint: boolean;
}

export interface TableColumn {
  label: string;
  end: boolean;
}

/** A table as drawn at a width: `narrow: false` columns left out when narrow, each row's cells to its columns; a `muted` row is dimmed. */
export interface Table {
  title?: string;
  columns: TableColumn[];
  rows: { cells: TableCell[]; muted: boolean }[];
  empty?: string;
}
