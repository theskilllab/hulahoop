import { useSyncExternalStore } from "react";
import { invoke } from "./api";
import { announceOnce, installedNotes, releaseUrl } from "./releaseNotes";
import { hasDesktopShell } from "./shell";

/**
 * What "What's new" shows: the dialog with the offered or the installed
 * release's notes, and the one-time "Updated to …" line. The banner and the
 * menu only call this store; `WhatsNew` renders it.
 */

/** Which release the dialog shows: the offered one, the installed one, or none. */
export type Shown = "offer" | "installed" | null;

/** The store's state. `installed` is the running version, null outside the desktop shell. */
export interface WhatsNewState {
  shown: Shown;
  installed: string | null;
  updatedTo: string | null;
}

let state: WhatsNewState = { shown: null, installed: null, updatedTo: null };
let started: Promise<void> | null = null;
const listeners = new Set<() => void>();

function publish(next: Partial<WhatsNewState>): void {
  state = { ...state, ...next };
  for (const listener of [...listeners]) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The store's state, for the dialog and the line after updating. */
export function useWhatsNew(): WhatsNewState {
  return useSyncExternalStore(subscribe, () => state);
}

async function learnVersion(): Promise<void> {
  if (!hasDesktopShell()) return;
  try {
    const installed = await invoke<string>("app_version");
    if (typeof installed !== "string") return;
    publish({ installed, updatedTo: announceOnce(installed) ? installed : null });
  } catch {
    // A shell that cannot say its version shows nothing here.
  }
}

/** Asks `app_version` once (desktop shell only) and decides `updatedTo`. Safe to call twice; never rejects. */
export function startWhatsNew(): Promise<void> {
  started ??= learnVersion();
  return started;
}

/** Opens the dialog on the offered release's notes. */
export function openOfferNotes(): void {
  publish({ shown: "offer" });
}

/**
 * The dialog when notes are saved for the installed version; else opens its
 * release page in the browser. Does nothing before the version is known.
 */
export function openInstalledNotes(): void {
  const { installed } = state;
  if (installed === null) return;
  if (installedNotes(installed) !== null) return publish({ shown: "installed" });
  void invoke("open_url", { url: releaseUrl(installed) }).catch(() => undefined);
}

/** Closes the dialog. */
export function closeWhatsNew(): void {
  publish({ shown: null });
}

/** Takes the "Updated to …" line away for the rest of this start. */
export function dismissUpdated(): void {
  publish({ updatedTo: null });
}
