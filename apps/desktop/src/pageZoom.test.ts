import { afterEach, describe, expect, it } from "vitest";
import { installPageZoomGuard } from "./pageZoom";

const sources = import.meta.glob<string>("./main.tsx", { query: "?raw", import: "default", eager: true });

let remove: (() => void) | null = null;

afterEach(() => {
  remove?.();
  remove = null;
  document.body.innerHTML = "";
});

/** An element deep in the page, as a pinch lands anywhere. */
function anywhere() {
  const outer = document.createElement("div");
  const inner = document.createElement("span");
  outer.append(inner);
  document.body.append(outer);
  return inner;
}

function wheel(target: Element, ctrlKey: boolean) {
  const event = new WheelEvent("wheel", { ctrlKey, deltaY: -40, bubbles: true, cancelable: true });
  target.dispatchEvent(event);
  return event;
}

function gesture(target: Element, type: string) {
  const event = Object.assign(new Event(type, { bubbles: true, cancelable: true }), { scale: 1.5 });
  target.dispatchEvent(event);
  return event;
}

describe("the page zoom guard", () => {
  it("stops a pinch (a ctrl wheel) from zooming the page, anywhere", () => {
    remove = installPageZoomGuard();
    expect(wheel(anywhere(), true).defaultPrevented).toBe(true);
  });

  it("leaves a plain wheel to scroll", () => {
    remove = installPageZoomGuard();
    expect(wheel(anywhere(), false).defaultPrevented).toBe(false);
  });

  it("stops Safari's gesture events", () => {
    remove = installPageZoomGuard();
    const target = anywhere();
    expect(gesture(target, "gesturestart").defaultPrevented).toBe(true);
    expect(gesture(target, "gesturechange").defaultPrevented).toBe(true);
    expect(gesture(target, "gestureend").defaultPrevented).toBe(true);
  });

  it("is gone once removed", () => {
    installPageZoomGuard()();
    const target = anywhere();
    expect(wheel(target, true).defaultPrevented).toBe(false);
    expect(gesture(target, "gesturechange").defaultPrevented).toBe(false);
  });

  it("is installed when the app starts", () => {
    const main = sources["./main.tsx"];
    expect(main).toMatch(/import \{[^}]*\binstallPageZoomGuard\b[^}]*\} from "\.\/pageZoom";/);
    expect(main).toMatch(/^installPageZoomGuard\(\);$/m);
  });
});
