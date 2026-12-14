import { useSyncExternalStore } from "react";

/**
 * The widest window that shows a pull request's list or its detail, not both.
 * The `.prsplit` media query in `styles.css` uses the same number.
 */
export const PR_ONE_PANE = 900;

function subscribe(onChange: () => void) {
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

const snapshot = () => window.innerWidth <= PR_ONE_PANE;

/** Whether the Pull requests screen shows one pane at a time now; changes as the window is resized. */
export function useOnePane(): boolean {
  return useSyncExternalStore(subscribe, snapshot);
}
