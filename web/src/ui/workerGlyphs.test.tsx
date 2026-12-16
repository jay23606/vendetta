// Every built-in worker icon has a glyph and words here.
import { renderToStaticMarkup } from "react-dom/server";
import { expect, test } from "vitest";
import { builtInIcon, workerIconTitle } from "../kit/workers";
import { WorkerGlyph } from "./common";

const BUILT_IN = ["linux", "apple", "desktop", "laptop", "server", "raspberry-pi", "cloud"];

test("every built-in worker icon draws a glyph, never itself as text, and has its words", () => {
  for (const icon of BUILT_IN) {
    const drawn = renderToStaticMarkup(<WorkerGlyph icon={icon} />);
    expect(drawn, icon).toContain("<svg");
    expect(drawn, icon).not.toContain("worker-glyph__emoji");
    expect(builtInIcon(icon), icon).toBe(true);
    expect(workerIconTitle(icon), icon).not.toBe(icon);
  }
});
