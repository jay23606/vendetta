import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sparkPaths } from "./figures";
import { type UiNode, parseContributions, readOf } from "./ui";
import { targetOf } from "../model/slices/ui";

const page = JSON.parse(readFileSync(new URL("../../../tests/fixtures/resources-page.json", import.meta.url), "utf8")) as { nodes: Record<string, UiNode> };
const nav = JSON.parse(readFileSync(new URL("../../../tests/fixtures/resources-nav.json", import.meta.url), "utf8"));

const meterOf = (node: UiNode) => readOf(node).meter!;
const sparkOf = (node: UiNode) => readOf(node).sparkline!;
const tableOf = (node: UiNode, narrow: boolean) => (narrow ? readOf(node).narrow_table : readOf(node).table)!;

describe("figures, as the kit reads them", () => {
  it("reads a meter, its value kept to 0 to 1", () => {
    expect(meterOf({ kind: "meter", title: "CPU", value: 1.4, text: "140%", tone: "ask", style: "compact" })).toEqual({ title: "CPU", value: 1, text: "140%", tone: "ask", compact: true, spoken: "CPU, 140%" });
    expect(meterOf({ kind: "meter", title: "Swap", value: "x" }).value).toBe(0);
    for (const node of Object.values(page.nodes).filter((n) => n.kind === "meter")) expect(meterOf(node).title).not.toBe("");
  });

  it("scales a sparkline to its max, else its largest point, and leaves gaps for null", () => {
    const s = sparkOf({ kind: "sparkline", points: [0, 5, null, null, 10, "x"] });
    expect(s.heights).toEqual([0, 0.5, null, null, 1, null]);
    expect(s.runs).toEqual([[0, 1], [4]]);
    const { lines, fills } = sparkPaths(sparkOf({ kind: "sparkline", points: [0, 50, null, 100, 100], max: 100 }), 40, 10);
    expect(lines).toEqual(["M0 10 L10 5", "M30 0 L40 0"]);
    expect(fills[0]).toBe("M0 10 L10 5 L10 10 L0 10 Z");
    // A lone reading between gaps is a short level stroke across its step.
    expect(sparkPaths(sparkOf({ kind: "sparkline", points: [null, 50, null], max: 100 }), 20, 10).lines).toEqual(["M5 5 L15 5"]);
    expect(sparkOf({ kind: "sparkline", points: [0, 0] }).heights).toEqual([0, 0]);
    expect(sparkOf({ kind: "sparkline", points: Array(300).fill(1) }).heights).toHaveLength(240);
    // Bars: each point's share of the box; a negative one stays on the floor.
    expect(sparkOf({ kind: "sparkline", points: [50, null, 150, -5], max: 100 }).heights).toEqual([0.5, null, 1, 0]);
  });

  it("hides narrow: false columns when narrow, and fits each row's cells to the columns", () => {
    const node: UiNode = { kind: "table", columns: [{ label: "Agent" }, { label: "Project", narrow: false }, { label: "CPU", align: "end" }], rows: [{ cells: ["a", { text: "p", faint: true }, "3%"], tone: "muted" }, { cells: ["b"] }], empty: "None" };
    const wide = tableOf(node, false);
    expect(wide.columns.map((c) => c.label)).toEqual(["Agent", "Project", "CPU"]);
    expect(wide.rows[0].cells[1]).toEqual({ text: "p", mono: false, faint: true });
    expect(wide.rows[0].muted).toBe(true);
    const narrow = tableOf(node, true);
    expect(narrow.columns).toEqual([{ label: "Agent", end: false }, { label: "CPU", end: true }]);
    expect(narrow.rows.map((r) => r.cells.map((c) => c.text))).toEqual([["a", "3%"], ["b", ""]]);
    expect(tableOf(page.nodes["agents:edge"], false).empty).toBeTruthy();
  });
});

describe("the resources contribution and route", () => {
  it("reads a nav entry's status and key, a long status cut to twelve", () => {
    const [c] = parseContributions([{ plugin: "resources", ...nav }]);
    expect(c.key).toBe("f");
    expect(c.status?.text).toBe(nav.status.text);
    expect(c.status?.tone).toBe("ask");
    const [bad] = parseContributions([{ plugin: "p", id: "x", slot: "nav", label: "X", key: "F1", status: { text: "a much too long status" }, on: { page: "x" } }]);
    expect(bad.key).toBeUndefined();
    expect(bad.status?.text).toBe("a much too l");
  });

  it("opens another plugin's page from plugin_page", () => {
    const on = readOf({ kind: "button", on: { navigate: { plugin_page: { plugin: "resources", page: "resources" } } } }).on;
    expect(on).toBeDefined();
    expect(targetOf("dashboard", on!)).toEqual({ kind: "route", route: { kind: "plugin", plugin: "resources", page: "resources" } });
    expect(targetOf("dashboard", { navigate: { plugin_page: { plugin: "resources" } } })).toBeUndefined();
  });
});
