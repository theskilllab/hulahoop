/**
 * The keyboard's height on the phone, read from `visualViewport`: everything
 * fixed to the bottom ends at `--keyboard-h`, and `data-keyboard` marks the
 * keyboard as up, so iOS has no reason to scroll the page to a field.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installKeyboardInset } from "./keyboardInset";

class FakeViewport extends EventTarget {
  height = 844;
  width = 390;
  offsetTop = 0;
}

const root = document.documentElement;
let viewport: FakeViewport;
let uninstall: (() => void) | undefined;

function keyboard(height: number, event: "resize" | "scroll" = "resize") {
  viewport.height = 844 - height;
  viewport.dispatchEvent(new Event(event));
}

beforeEach(() => {
  viewport = new FakeViewport();
  Object.defineProperty(window, "visualViewport", { configurable: true, value: viewport });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: 844 });
  window.scrollTo = vi.fn() as unknown as typeof window.scrollTo;
  uninstall = installKeyboardInset();
});

afterEach(() => {
  uninstall?.();
  root.style.removeProperty("--keyboard-h");
  delete root.dataset.keyboard;
});

describe("installKeyboardInset", () => {
  it("sets --keyboard-h to what the keyboard covers and marks the keyboard as up", () => {
    keyboard(300);
    expect(root.style.getPropertyValue("--keyboard-h")).toBe("300px");
    expect(root.dataset.keyboard).toBeDefined();
  });

  it("puts the page back at the top, so nothing slides under the status bar", () => {
    keyboard(300);
    expect(window.scrollTo).toHaveBeenCalledWith(0, 0);
  });

  it("follows the viewport's scroll too", () => {
    keyboard(280, "scroll");
    expect(root.style.getPropertyValue("--keyboard-h")).toBe("280px");
  });

  it("does not count a small difference as the keyboard", () => {
    keyboard(60);
    expect(root.style.getPropertyValue("--keyboard-h")).toBe("60px");
    expect(root.dataset.keyboard).toBeUndefined();
  });

  it("goes back to 0 when the keyboard goes down", () => {
    keyboard(300);
    keyboard(0);
    expect(root.style.getPropertyValue("--keyboard-h")).toBe("0px");
    expect(root.dataset.keyboard).toBeUndefined();
  });

  it("stops listening once uninstalled", () => {
    uninstall?.();
    uninstall = undefined;
    keyboard(300);
    expect(root.dataset.keyboard).toBeUndefined();
  });
});
