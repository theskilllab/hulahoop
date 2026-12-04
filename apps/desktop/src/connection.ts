import { useSyncExternalStore } from "react";

/**
 * Whether the app can hear the server, as the live connection knows it:
 * `down` once it has been gone long enough to say so, `refused` when the
 * server turned the app away and trying again would not help.
 */
export type Connection = "ok" | "down" | "refused";

let current: Connection = "ok";
let retry: (() => void) | null = null;
const listeners = new Set<() => void>();

export function publishConnection(next: Connection): void {
  if (next === current) return;
  current = next;
  for (const listener of [...listeners]) listener();
}

/** The live connection hands over its "try again now", or takes it back with null. */
export function offerRetry(now: (() => void) | null): void {
  retry = now;
}

/** Skips the wait before the next attempt. Does nothing while connected. */
export function retryNow(): void {
  retry?.();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useConnection(): Connection {
  return useSyncExternalStore(subscribe, () => current);
}
