import { useEffect, useRef } from "react";
import { RETRY_DELAYS_MS, subscribe } from "./ws";

/**
 * What the server says changed, so a screen reloads when something it shows
 * changed and not on a timer.
 *
 * The app keeps one `workspaceChanges` subscription for the workspace on
 * screen. An event names tables and ids, never content: each screen decides
 * whether it shows any of that and reloads through its usual queries.
 */

export interface WorkspaceChange {
  tables: string[];
  /** The tasks the changed rows belong to; empty when the server could not tell. */
  issueIds: string[];
  /** The runs the changed rows belong to; empty when the server could not tell. */
  runIds: string[];
  /** Events were missed (the connection dropped, or this client fell behind): reload everything shown. */
  reloadAll: boolean;
}

export const WORKSPACE_CHANGES_SUBSCRIPTION = `subscription ($workspaceId: UUID!) { workspaceChanges(workspaceId: $workspaceId) { tables issueIds runIds reloadAll } }`;

/**
 * The safety net under the events: every screen still reloads this often, so a
 * missed event or a connection that died without saying so costs at most this
 * much staleness.
 */
export const FALLBACK_POLL_MS = 60_000;

const RELOAD_ALL: WorkspaceChange = { tables: [], issueIds: [], runIds: [], reloadAll: true };

type Listener = (change: WorkspaceChange) => void;
const listeners = new Set<Listener>();

/** Hands a change to every screen that is listening. */
export function announce(change: WorkspaceChange) {
  for (const listener of [...listeners]) listener(change);
}

/** Listens for changes until the returned function is called. */
export function onWorkspaceChange(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * Keeps the subscription for one workspace open, reconnecting with backoff
 * when it drops (a server restart, the Mac sleeping). Whatever was missed while
 * it was down is unknown, so every reconnect asks the screens to reload.
 * Returns a function that closes it. A null workspace opens nothing.
 */
export function watchWorkspace(workspaceId: string | null): () => void {
  if (!workspaceId) return () => {};
  let stop: (() => void) | null = null;
  let cancelled = false;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let attempt = 0;
  // The first connection follows the screens' own first load; later ones follow a gap.
  let connectedBefore = false;

  const again = () => {
    if (cancelled) return;
    stop = null;
    const delay = RETRY_DELAYS_MS[Math.min(attempt, RETRY_DELAYS_MS.length - 1)];
    attempt += 1;
    retry = setTimeout(open, delay);
  };

  function open() {
    retry = undefined;
    subscribe<{ workspaceChanges: WorkspaceChange }>(
      WORKSPACE_CHANGES_SUBSCRIPTION,
      { workspaceId },
      {
        ready: () => {
          if (cancelled) return;
          attempt = 0;
          if (connectedBefore) announce(RELOAD_ALL);
          connectedBefore = true;
        },
        next: (data) => {
          if (!cancelled) announce(data.workspaceChanges);
        },
        // A refused subscription (signed out, removed from the workspace) is not
        // retried: the fallback poll keeps the screens honest, and the next
        // request says why.
        error: (_message, retryable) => {
          if (retryable) again();
        },
        complete: () => again(),
      },
    )
      .then((unsubscribe) => {
        if (cancelled) unsubscribe();
        else stop = unsubscribe;
      })
      .catch(() => again());
  }

  open();
  return () => {
    cancelled = true;
    if (retry !== undefined) clearTimeout(retry);
    stop?.();
  };
}

/** True when the change touches any of `tables`. */
export function touches(change: WorkspaceChange, tables: readonly string[]): boolean {
  return change.tables.some((table) => tables.includes(table));
}

/**
 * True when the change may concern `id`: it names that id, or names none
 * (a deleted row, or a table that does not say whose it is).
 */
export function concerns(ids: readonly string[], id: string): boolean {
  return ids.length === 0 || ids.includes(id);
}

/**
 * Runs `reload` when a change `matches`, when events were missed, and every
 * {@link FALLBACK_POLL_MS} as a safety net. It never runs two at once: a change
 * that arrives during a reload runs exactly one more after it, so the last
 * thing on screen is never older than the last event.
 *
 * It does not load on mount; the screen does that itself.
 */
export function useReloadOnChange(
  reload: () => Promise<unknown> | unknown,
  matches: (change: WorkspaceChange) => boolean,
  enabled = true,
) {
  const latestReload = useRef(reload);
  latestReload.current = reload;
  const latestMatches = useRef(matches);
  latestMatches.current = matches;

  useEffect(() => {
    if (!enabled) return;
    let alive = true;
    let running = false;
    let queued = false;

    const run = async () => {
      if (!alive) return;
      if (running) {
        queued = true;
        return;
      }
      running = true;
      try {
        await latestReload.current();
      } catch {
        // The reload reports its own failure; the next event or poll tries again.
      } finally {
        running = false;
      }
      if (queued) {
        queued = false;
        void run();
      }
    };

    const stop = onWorkspaceChange((change) => {
      if (change.reloadAll || latestMatches.current(change)) void run();
    });
    const timer = setInterval(() => {
      if (typeof document === "undefined" || document.visibilityState === "visible") void run();
    }, FALLBACK_POLL_MS);
    return () => {
      alive = false;
      stop();
      clearInterval(timer);
    };
  }, [enabled]);
}
