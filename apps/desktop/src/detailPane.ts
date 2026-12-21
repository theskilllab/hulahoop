import { useCallback, useSyncExternalStore } from "react";
import type { ScreenName } from "./devices";
import { useDevice } from "./useDevice";

/** What a list-and-detail screen needs to draw its detail on a tablet. */
export interface DetailPaneState {
  /** The detail can be closed here: only on a tablet. */
  closable: boolean;
  /** The detail is drawn; always true where it cannot be closed. */
  open: boolean;
  close: () => void;
  show: () => void;
}

// Kept for the life of the app, so a screen left with its detail closed is
// still closed when the person comes back to it.
const closed = new Set<ScreenName>();
const listeners = new Set<() => void>();

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  return () => {
    listeners.delete(onChange);
  };
}

function notify() {
  for (const listener of listeners) listener();
}

/** Whether `screen`'s detail is shown, and the means to close and show it again. */
export function useDetailPane(screen: ScreenName): DetailPaneState {
  const closable = useDevice() === "tablet";
  const isClosed = useSyncExternalStore(subscribe, () => closed.has(screen));
  const close = useCallback(() => {
    if (closed.has(screen)) return;
    closed.add(screen);
    notify();
  }, [screen]);
  const show = useCallback(() => {
    if (closed.delete(screen)) notify();
  }, [screen]);
  return { closable, open: !closable || !isClosed, close, show };
}

/** Opens every detail pane again, as a restart of the app does; for tests. */
export function resetDetailPanes() {
  if (closed.size === 0) return;
  closed.clear();
  notify();
}
