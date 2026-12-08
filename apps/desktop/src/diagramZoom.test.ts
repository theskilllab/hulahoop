import { describe, expect, it } from "vitest";
import { ZOOM_MAX, ZOOM_MIN, ZOOM_STEPS, anchoredScroll, clampZoom, stepZoom, wheelZoom, zoomKey } from "./diagramZoom";

const SEVEN = [0.5, 0.67, 0.8, 1, 1.25, 1.5, 2];

const key = (over: Partial<Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">>) => ({
  key: "",
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  ...over,
});

describe("the zoom steps", () => {
  it("are the prototype's seven, from 50% to 200%", () => {
    expect([...ZOOM_STEPS]).toEqual(SEVEN);
    expect(ZOOM_MIN).toBe(0.5);
    expect(ZOOM_MAX).toBe(2);
  });

  it("walk up through every step and stop at 200%", () => {
    let zoom = 0.5;
    const seen = [zoom];
    for (let i = 0; i < 8; i++) {
      zoom = stepZoom(zoom, 1);
      seen.push(zoom);
    }
    expect(seen).toEqual([...SEVEN, 2, 2]);
  });

  it("walk down through every step and stop at 50%", () => {
    let zoom = 2;
    const seen = [zoom];
    for (let i = 0; i < 8; i++) {
      zoom = stepZoom(zoom, -1);
      seen.push(zoom);
    }
    expect(seen).toEqual([...SEVEN].reverse().concat([0.5, 0.5]));
  });

  it("go to the next step when a pinch left the zoom between two", () => {
    expect(stepZoom(0.9, 1)).toBe(1);
    expect(stepZoom(0.9, -1)).toBe(0.8);
    expect(stepZoom(1.3, 1)).toBe(1.5);
    expect(stepZoom(1.3, -1)).toBe(1.25);
  });

  it("treat a zoom within a thousandth of a step as that step", () => {
    expect(stepZoom(1.0004, 1)).toBe(1.25);
    expect(stepZoom(0.9996, -1)).toBe(0.8);
  });
});

describe("clampZoom", () => {
  it("rounds to two decimals and keeps the zoom between 50% and 200%", () => {
    expect(clampZoom(1.234)).toBe(1.23);
    expect(clampZoom(0.666)).toBe(0.67);
    expect(clampZoom(0.1)).toBe(0.5);
    expect(clampZoom(5)).toBe(2);
    expect(clampZoom(1)).toBe(1);
  });
});

describe("wheelZoom", () => {
  it("zooms by exp(-deltaY / 200), clamped", () => {
    expect(wheelZoom(1, 0)).toBe(1);
    expect(wheelZoom(1, -100)).toBe(clampZoom(Math.exp(0.5)));
    expect(wheelZoom(1, 100)).toBe(clampZoom(Math.exp(-0.5)));
    expect(wheelZoom(1.9, -1000)).toBe(2);
    expect(wheelZoom(0.6, 1000)).toBe(0.5);
  });
});

describe("anchoredScroll", () => {
  it("keeps the point under the cursor still", () => {
    // A point 100 px into the frame, scrolled by 50, sits at 150 of the content;
    // at twice the size it is at 300, so the frame scrolls to 200.
    expect(anchoredScroll(50, 100, 1, 2)).toBe(200);
    expect(anchoredScroll(200, 100, 2, 1)).toBe(50);
    expect(anchoredScroll(0, 0, 1, 1.5)).toBe(0);
  });
});

describe("zoomKey", () => {
  it("reads Cmd and Ctrl alike", () => {
    for (const modifier of [{ metaKey: true }, { ctrlKey: true }]) {
      expect(zoomKey(key({ ...modifier, key: "=" }))).toBe("in");
      expect(zoomKey(key({ ...modifier, key: "+", shiftKey: true }))).toBe("in");
      expect(zoomKey(key({ ...modifier, key: "+" }))).toBe("in");
      expect(zoomKey(key({ ...modifier, key: "-" }))).toBe("out");
      expect(zoomKey(key({ ...modifier, key: "0" }))).toBe("reset");
    }
  });

  it("ignores the keys without a modifier, with Alt, and Shift with anything but +", () => {
    expect(zoomKey(key({ key: "=" }))).toBeNull();
    expect(zoomKey(key({ key: "-" }))).toBeNull();
    expect(zoomKey(key({ key: "0" }))).toBeNull();
    expect(zoomKey(key({ metaKey: true, altKey: true, key: "=" }))).toBeNull();
    expect(zoomKey(key({ ctrlKey: true, altKey: true, key: "0" }))).toBeNull();
    expect(zoomKey(key({ metaKey: true, shiftKey: true, key: "=" }))).toBeNull();
    expect(zoomKey(key({ ctrlKey: true, shiftKey: true, key: "-" }))).toBeNull();
    expect(zoomKey(key({ metaKey: true, key: "s" }))).toBeNull();
  });
});
