import { pressBack } from "./backControl";

/** A back swipe starts within this many px of the left edge… */
export const EDGE = 24;
/** …ends at least this far to the right of where it started… */
export const MIN_RIGHT = 70;
/** …having moved less than this up or down. The prototype's numbers. */
export const MAX_DRIFT = 60;

/** A point on the screen, in CSS px. */
export interface Point {
  x: number;
  y: number;
}

/** Whether a touch from `from` to `to` is the back swipe. */
export function isBackSwipe(from: Point, to: Point): boolean {
  return from.x <= EDGE && to.x - from.x >= MIN_RIGHT && Math.abs(to.y - from.y) < MAX_DRIFT;
}

// A sheet, a dialog or a dropdown's sheet shows Done or Close, not Back, so the swipe leaves it alone.
const COVERED = "dialog[open], .sel-scrim";

/**
 * Listens on the document for the edge swipe and presses the newest back
 * control when one ends. The web view does not give iOS's own swipe, so the
 * app recognises it. Every listener is passive and none prevents a default:
 * the board's sideways scroll and the diff's keep working, from the edge too.
 * Returns the function that stops listening.
 */
export function installSwipeBack(): () => void {
  let start: Point | null = null;
  const onStart = (event: TouchEvent) => {
    const touch = event.touches.length === 1 ? event.touches[0] : undefined;
    start = touch ? { x: touch.clientX, y: touch.clientY } : null;
  };
  const onEnd = (event: TouchEvent) => {
    const from = start;
    start = null;
    const touch = event.changedTouches[0];
    if (!from || !touch || !isBackSwipe(from, { x: touch.clientX, y: touch.clientY })) return;
    if (document.querySelector(COVERED)) return;
    pressBack();
  };
  const onCancel = () => {
    start = null;
  };
  const options = { passive: true } as const;
  document.addEventListener("touchstart", onStart, options);
  document.addEventListener("touchend", onEnd, options);
  document.addEventListener("touchcancel", onCancel, options);
  return () => {
    document.removeEventListener("touchstart", onStart);
    document.removeEventListener("touchend", onEnd);
    document.removeEventListener("touchcancel", onCancel);
  };
}
