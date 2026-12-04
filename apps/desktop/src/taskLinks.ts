import { useSyncExternalStore } from "react";

/**
 * The tasks a piece of text can link to, and how to open one. The app
 * publishes them once; every place that renders markdown reads them here, so
 * a key such as `HUL-3` is a link wherever it is written, with nothing passed
 * down through the screens in between.
 */
export interface TaskLinks {
  /** The keys of the tasks the app has loaded. Only these become links. */
  keys: string[];
  open: (key: string) => void;
}

const NONE: TaskLinks = { keys: [], open: () => {} };

let current: TaskLinks = NONE;
const listeners = new Set<() => void>();

export function publishTaskLinks(next: TaskLinks | null): void {
  current = next ?? NONE;
  for (const listener of [...listeners]) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useTaskLinks(): TaskLinks {
  return useSyncExternalStore(subscribe, () => current);
}
