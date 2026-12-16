import { describe, expect, test } from "vitest";
import fixture from "../../../fixtures/kit/colors.json";
import { contextAccent } from "./accent";
import { PROJECT_COLORS, PROJECT_COLOR_NAMES, colorsByProject, managerColor, parseColors, projectColor, recolored } from "./colors";

// Replays fixtures/kit/colors.json, which the kit's own tests and iOS read too.
describe("a manager's colour", () => {
  for (const { key, project, index } of fixture.managers as { key: string; project?: number; index: number }[]) {
    test(`${JSON.stringify(key)} with project colour ${project ?? "none"} is ${index}`, () => {
      expect(managerColor(key, project)).toBe(index);
    });
  }
});

describe("what the lists colour from", () => {
  const read = (colors: unknown) => parseColors({ colors });
  test("every kept colour of one's own, a project with no live agent's too", () => {
    const kept = read([{ project: "atlas", color: 7 }, { project: "ended", color: 2 }, { project: "theirs", person: "ana", color: 9 }, { project: "bad", color: 12 }, { project: "half", color: 1.5 }, { color: 3 }]);
    expect(colorsByProject(kept)).toEqual(new Map([["atlas", 7], ["ended", 2]]));
    expect(colorsByProject(undefined).size).toBe(0);
    expect(colorsByProject(read(undefined)).size).toBe(0);
  });
  test("a recolour shows at once, and the manager moves off it", () => {
    const colors = read([{ project: "atlas", color: 7 }]);
    const red = recolored(colors, "atlas", 4);
    expect(colorsByProject(red).get("atlas")).toBe(4);
    expect(colorsByProject(recolored(red, "ended", 11)).get("ended")).toBe(11);
    // Whichever colour the project takes, its manager keeps another.
    for (let color = 0; color < 12; color++) expect(managerColor("t-manager", colorsByProject(recolored(colors, "atlas", color)).get("atlas"))).not.toBe(color);
    // A shared project of the same name keeps its own colour.
    const shared = [{ project: "atlas", person: "ana", color: 1 }];
    expect(recolored(shared, "atlas", 5)).toContainEqual({ project: "atlas", person: "ana", color: 1 });
    expect(recolored(shared, "atlas", 5, "ana")).toEqual([{ project: "atlas", person: "ana", color: 5 }]);
  });
});

describe("project colors", () => {
  test("each of the 12 has its own name, by its hue", () => {
    expect(PROJECT_COLOR_NAMES).toHaveLength(PROJECT_COLORS);
    expect([PROJECT_COLOR_NAMES[0], PROJECT_COLOR_NAMES[6], PROJECT_COLOR_NAMES[11]]).toEqual(["Amber", "Blue", "Orange"]);
  });

  test("each theme's colours and accents are the kit's, round the 12", () => {
    for (let color = 0; color < PROJECT_COLORS; color++) {
      expect(projectColor(color, false)).toBe(fixture.project.light[color]);
      expect(projectColor(color, true)).toBe(fixture.project.dark[color]);
      const accent = contextAccent(color);
      expect([accent.light, accent.dark]).toEqual([fixture.accent.light[color], fixture.accent.dark[color]]);
    }
    expect(projectColor(12, true)).toBe(projectColor(0, true));
    expect(projectColor(-1, false)).toBe(projectColor(11, false));
  });

  test("the accent's foreground is the better of white and black", () => {
    expect(contextAccent(6)).toMatchObject({ onLight: "#ffffff" });
    expect(contextAccent(1).onDark).toBe("#000000");
  });
});
