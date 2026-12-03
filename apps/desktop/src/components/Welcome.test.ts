import { describe, expect, it } from "vitest";

import css from "./Welcome.css?raw";

// jsdom does no layout, so the centring the welcome screen promises is checked
// in the stylesheet's text.

function bodyOf(selector: string): string {
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const rule = [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].find((match) =>
    match[1].split(",").map((part) => part.trim()).includes(selector),
  );
  return rule?.[2] ?? "";
}

describe("Welcome.css", () => {
  it("is read by the tests, not emptied", () => {
    expect(css.trim()).not.toBe("");
  });

  it("centres the welcome column both ways on the theme's background", () => {
    const welcome = bodyOf(".welcome");
    expect(welcome).toMatch(/display:\s*grid/);
    expect(welcome).toMatch(/place-items:\s*center/);
    expect(welcome).toMatch(/background:\s*var\(--bg\)/);
  });

  // styles.css colours every `label` muted; the tile is a label, so its title
  // needs its own colour to read as text rather than as a hint.
  it("gives the choice tiles the text colour, not the label's muted one", () => {
    expect(bodyOf(".wl-choice")).toMatch(/color:\s*var\(--text\)/);
  });

  it("uses no literal colour", () => {
    expect(css).not.toMatch(/#[0-9a-fA-F]{3,8}\b|rgba?\(|hsla?\(/);
  });
});
