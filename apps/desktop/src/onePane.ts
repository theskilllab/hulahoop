import { useSyncExternalStore } from "react";
import { deviceFor } from "./devices";
import { isMobileShell } from "./shell";

/**
 * The widest window that shows a pull request's list or its detail, not both.
 * The `.prsplit` media query in `styles.css` uses the same number.
 */
export const PR_ONE_PANE = 900;

function subscribe(onChange: () => void) {
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

// A tablet always shows the list and the detail together, whatever its width.
const snapshot = () => window.innerWidth <= PR_ONE_PANE && deviceFor(window.innerWidth, isMobileShell()) !== "tablet";

/** Whether the Pull requests screen shows one pane at a time now (never on a tablet); changes as the window is resized. */
export function useOnePane(): boolean {
  return useSyncExternalStore(subscribe, snapshot);
}
