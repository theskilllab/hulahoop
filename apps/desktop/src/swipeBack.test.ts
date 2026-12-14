/**
 * The back swipe in parts: which touches count as one (`isBackSwipe`), which
 * back control a swipe presses (`useBackControl`, `pressBack`), and the
 * document listener that joins them (`installSwipeBack`).
 */
import { fireEvent, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pressBack, useBackControl } from "./backControl";
import { EDGE, MAX_DRIFT, MIN_RIGHT, installSwipeBack, isBackSwipe } from "./swipeBack";

describe("the swipe's numbers", () => {
  it("are the prototype's: 24px edge, 70px right, under 60px drift", () => {
    expect(EDGE).toBe(24);
    expect(MIN_RIGHT).toBe(70);
    expect(MAX_DRIFT).toBe(60);
  });
});

describe("isBackSwipe", () => {
  const from = { x: 4, y: 300 };

  it("is a swipe from the edge that goes far enough right", () => {
    expect(isBackSwipe(from, { x: 4 + MIN_RIGHT, y: 300 })).toBe(true);
    expect(isBackSwipe({ x: EDGE, y: 300 }, { x: EDGE + 200, y: 320 })).toBe(true);
  });

  it("is not one that starts past the edge", () => {
    expect(isBackSwipe({ x: EDGE + 1, y: 300 }, { x: EDGE + 201, y: 300 })).toBe(false);
    expect(isBackSwipe({ x: 200, y: 300 }, { x: 380, y: 300 })).toBe(false);
  });

  it("is not one that moves left", () => {
    expect(isBackSwipe({ x: 20, y: 300 }, { x: 2, y: 300 })).toBe(false);
  });

  it("is not one that moves too little", () => {
    expect(isBackSwipe(from, { x: 4 + MIN_RIGHT - 1, y: 300 })).toBe(false);
  });

  it("is not one that drifts MAX_DRIFT or more up or down", () => {
    expect(isBackSwipe(from, { x: 200, y: 300 + MAX_DRIFT })).toBe(false);
    expect(isBackSwipe(from, { x: 200, y: 300 - MAX_DRIFT })).toBe(false);
    expect(isBackSwipe(from, { x: 200, y: 300 + MAX_DRIFT - 1 })).toBe(true);
  });
});

describe("useBackControl and pressBack", () => {
  it("presses nothing when no back control shows", () => {
    expect(pressBack()).toBe(false);
  });

  it("presses the newest back control on screen", () => {
    const older = vi.fn();
    const newer = vi.fn();
    const first = renderHook(() => useBackControl(older));
    const second = renderHook(() => useBackControl(newer));
    expect(pressBack()).toBe(true);
    expect(newer).toHaveBeenCalledTimes(1);
    expect(older).not.toHaveBeenCalled();
    second.unmount();
    expect(pressBack()).toBe(true);
    expect(older).toHaveBeenCalledTimes(1);
    first.unmount();
    expect(pressBack()).toBe(false);
  });

  it("leaves out a control that is not shown, and takes it in when it shows", () => {
    const onBack = vi.fn();
    const hook = renderHook(({ shown }) => useBackControl(onBack, shown), { initialProps: { shown: false } });
    expect(pressBack()).toBe(false);
    hook.rerender({ shown: true });
    expect(pressBack()).toBe(true);
    expect(onBack).toHaveBeenCalledTimes(1);
    hook.unmount();
  });

  it("calls the latest callback, and a new callback does not move it to the top", () => {
    const below = vi.fn();
    const above = vi.fn();
    const later = vi.fn();
    const lower = renderHook(({ onBack }) => useBackControl(onBack), { initialProps: { onBack: below } });
    const upper = renderHook(() => useBackControl(above));
    lower.rerender({ onBack: later });
    pressBack();
    expect(above).toHaveBeenCalledTimes(1);
    upper.unmount();
    pressBack();
    expect(later).toHaveBeenCalledTimes(1);
    expect(below).not.toHaveBeenCalled();
    lower.unmount();
  });
});

/** A one-finger touch from `from` to `to`, as iOS sends it; whether each event went undefaulted. */
function swipe(target: Element, from: { x: number; y: number }, to: { x: number; y: number }) {
  const started = fireEvent.touchStart(target, { touches: [{ clientX: from.x, clientY: from.y }] });
  const ended = fireEvent.touchEnd(target, { changedTouches: [{ clientX: to.x, clientY: to.y }] });
  return started && ended;
}

describe("installSwipeBack", () => {
  let stop: () => void;
  beforeEach(() => {
    stop = installSwipeBack();
  });
  afterEach(() => {
    stop();
    document.body.innerHTML = "";
  });

  it("presses the back control on a swipe from the edge, and never prevents the touch", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    expect(swipe(document.body, { x: 5, y: 300 }, { x: 160, y: 310 })).toBe(true);
    expect(onBack).toHaveBeenCalledTimes(1);
    hook.unmount();
  });

  it("does nothing for a swipe that starts away from the edge", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    swipe(document.body, { x: 200, y: 300 }, { x: 380, y: 300 });
    expect(onBack).not.toHaveBeenCalled();
    hook.unmount();
  });

  it("does nothing for a two-finger touch", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    fireEvent.touchStart(document.body, {
      touches: [
        { clientX: 5, clientY: 300 },
        { clientX: 40, clientY: 300 },
      ],
    });
    fireEvent.touchEnd(document.body, { changedTouches: [{ clientX: 160, clientY: 300 }] });
    expect(onBack).not.toHaveBeenCalled();
    hook.unmount();
  });

  it("does nothing after a cancelled touch", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    fireEvent.touchStart(document.body, { touches: [{ clientX: 5, clientY: 300 }] });
    fireEvent.touchCancel(document.body, { changedTouches: [{ clientX: 60, clientY: 300 }] });
    fireEvent.touchEnd(document.body, { changedTouches: [{ clientX: 160, clientY: 300 }] });
    expect(onBack).not.toHaveBeenCalled();
    hook.unmount();
  });

  it("does nothing while a dialog is open", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    const dialog = document.createElement("dialog");
    dialog.setAttribute("open", "");
    document.body.append(dialog);
    swipe(dialog, { x: 5, y: 300 }, { x: 160, y: 300 });
    expect(onBack).not.toHaveBeenCalled();
    hook.unmount();
  });

  it("does nothing while a dropdown's sheet is open", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    const scrim = document.createElement("div");
    scrim.className = "sel-scrim";
    document.body.append(scrim);
    swipe(document.body, { x: 5, y: 300 }, { x: 160, y: 300 });
    expect(onBack).not.toHaveBeenCalled();
    hook.unmount();
  });

  it("stops listening once stopped", () => {
    const onBack = vi.fn();
    const hook = renderHook(() => useBackControl(onBack));
    stop();
    swipe(document.body, { x: 5, y: 300 }, { x: 160, y: 300 });
    expect(onBack).not.toHaveBeenCalled();
    hook.unmount();
    stop = installSwipeBack();
  });
});
