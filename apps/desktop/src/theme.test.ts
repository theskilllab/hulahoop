import { describe, expect, it } from "vitest";
import { applyTheme } from "./theme";

describe("applyTheme", () => {
  it("announces the change as a hulahoop:theme window event", () => {
    let seen = 0;
    let paletteWhenSeen: string | undefined;
    const listener = () => {
      seen += 1;
      paletteWhenSeen = document.documentElement.dataset.palette;
    };
    window.addEventListener("hulahoop:theme", listener);
    try {
      applyTheme("mocha");
    } finally {
      window.removeEventListener("hulahoop:theme", listener);
    }
    expect(seen).toBe(1);
    // Listeners read the theme already applied.
    expect(paletteWhenSeen).toBe("mocha");
  });
});
