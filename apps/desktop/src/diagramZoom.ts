/// The workflow diagram's zoom, as the v0.2.0 prototype has it: fixed steps for
/// the buttons and the shortcuts, and any value in between for a pinch.

/** The zooms the buttons and the shortcuts move through. */
export const ZOOM_STEPS: readonly number[] = [0.5, 0.67, 0.8, 1, 1.25, 1.5, 2];
/** The smallest zoom. */
export const ZOOM_MIN = 0.5;
/** The largest zoom. */
export const ZOOM_MAX = 2;

// A pinch can leave the zoom a hair off a step; within this it counts as on it.
const TOLERANCE = 0.001;

/** Rounds to two decimals and clamps to the range. */
export function clampZoom(zoom: number): number {
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(zoom * 100) / 100));
}

/** The next fixed step above (direction 1) or below (-1); the end of the range when there is none. */
export function stepZoom(zoom: number, direction: 1 | -1): number {
  if (direction === 1) return ZOOM_STEPS.find((step) => step > zoom + TOLERANCE) ?? ZOOM_MAX;
  return [...ZOOM_STEPS].reverse().find((step) => step < zoom - TOLERANCE) ?? ZOOM_MIN;
}

/** The zoom a pinch reported as a ctrl-wheel event asks for. */
export function wheelZoom(zoom: number, deltaY: number): number {
  return clampZoom(zoom * Math.exp(-deltaY / 200));
}

/** The scroll offset that keeps the point `offset` px into the frame still when the zoom goes `from` → `to`. */
export function anchoredScroll(scroll: number, offset: number, from: number, to: number): number {
  return ((scroll + offset) / from) * to - offset;
}

/** The zoom action a key press stands for, or null. */
export function zoomKey(
  event: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "altKey" | "shiftKey">,
): "in" | "out" | "reset" | null {
  if (!(event.metaKey || event.ctrlKey) || event.altKey) return null;
  // On most layouts `+` needs Shift, so Shift is allowed with it and nothing else.
  if (event.shiftKey && event.key !== "+") return null;
  if (event.key === "=" || event.key === "+") return "in";
  if (event.key === "-") return "out";
  if (event.key === "0") return "reset";
  return null;
}
