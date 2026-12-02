import { describe, expect, it } from "vitest";
import css from "../styles.css?raw";

/** The declarations of every rule whose selector list is exactly `selector`. */
function rulesFor(selector: string): string[] {
  const found: string[] = [];
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (match[1].trim() === selector) found.push(match[2]);
  }
  return found;
}

describe("Lumi styles", () => {
  // jsdom does no layout, so the guard is the declaration itself: an implicit
  // `auto` column grows to the unwrapped "Looking at" line and clips Send.
  it("keeps a long context line from widening the panel", () => {
    const panel = rulesFor(".as-panel").join(";");
    expect(panel).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)/);
  });
});
