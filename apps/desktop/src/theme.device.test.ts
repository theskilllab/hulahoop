/** The theme text names the device it is read on: "with your iPhone" on a phone, "with your Mac" on the Mac. */
import { describe, expect, it } from "vitest";
import { THEMES, themeBlurb } from "./theme";

const matchSystem = THEMES.find((theme) => theme.blurb.includes("with your Mac"))!;

describe("themeBlurb", () => {
  it("keeps the Mac's text on the Mac", () => {
    expect(themeBlurb(matchSystem, "Mac")).toBe(matchSystem.blurb);
  });

  it("names the iPhone on an iPhone and the iPad on an iPad", () => {
    expect(themeBlurb(matchSystem, "iPhone")).toBe("Switches between Default Light and Default Dark with your iPhone.");
    expect(themeBlurb(matchSystem, "iPad")).toBe("Switches between Default Light and Default Dark with your iPad.");
  });

  it("leaves a text that names no device as it is", () => {
    const other = THEMES.find((theme) => !theme.blurb.includes("Mac"))!;
    expect(themeBlurb(other, "iPhone")).toBe(other.blurb);
  });
});
