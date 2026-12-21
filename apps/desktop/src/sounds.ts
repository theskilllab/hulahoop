/**
 * The Inbox and Done sounds: when to play one, decided here from two task
 * lists in a row, and played by the shell (`src-tauri/src/sound/`) so they are
 * heard while the window is in the background.
 */
import { invoke, type IssueSummary } from "./api";
import { inboxItems } from "./inbox";
import { hasShell } from "./menu";

/** A sound the shell can play; `both` is the Inbox notes, then the Done notes. */
export type Sound = "inbox" | "done" | "both";

/** Where "Play sounds" is kept on this device. */
export const SOUNDS_KEY = "hulahoop.sounds";

/** True unless the person switched sounds off on this device. */
export function soundsOn(): boolean {
  return localStorage.getItem(SOUNDS_KEY) !== "off";
}

const soundsListeners = new Set<() => void>();

/** Keeps "Play sounds" on this device and tells every listener. */
export function setSoundsOn(on: boolean): void {
  localStorage.setItem(SOUNDS_KEY, on ? "on" : "off");
  for (const listener of soundsListeners) listener();
}

/**
 * Calls `listener` whenever "Play sounds" is switched in this window, and
 * returns the means to stop. A `storage` event would not do: it never fires in
 * the window that wrote the key.
 */
export function onSoundsChange(listener: () => void): () => void {
  soundsListeners.add(listener);
  return () => soundsListeners.delete(listener);
}

/** What the last list held: the Inbox count and each task's status. */
export interface Seen {
  inbox: number;
  statuses: Map<string, string>;
}

/** What a list holds, to compare the next one with. */
export function seenIn(issues: IssueSummary[]): Seen {
  return { inbox: inboxItems(issues).length, statuses: new Map(issues.map((issue) => [issue.id, issue.status])) };
}

/** What changed from one list to the next. */
export interface Change {
  inboxUp: boolean;
  /** A task unfinished before is `done` now. */
  done: boolean;
  /** Tasks unfinished before and absent now: they may have reached Done out of the list's sight. */
  gone: string[];
}

const unfinished = (status: string | undefined) => status !== undefined && status !== "done" && status !== "cancelled";

/** Compares a list with what the last one held. Tasks joining the list count for nothing. */
export function changeBetween(before: Seen, issues: IssueSummary[]): Change {
  const now = new Map(issues.map((issue) => [issue.id, issue.status]));
  const done = issues.some((issue) => issue.status === "done" && unfinished(before.statuses.get(issue.id)));
  const gone = [...before.statuses].filter(([id, status]) => unfinished(status) && !now.has(id)).map(([id]) => id);
  return { inboxUp: inboxItems(issues).length > before.inbox, done, gone };
}

/** The sound a change calls for. The Inbox sound is skipped while the person watches the Inbox arrive. */
export function soundFor(input: { on: boolean; inboxUp: boolean; done: boolean; watchingInbox: boolean }): Sound | null {
  if (!input.on) return null;
  const inbox = input.inboxUp && !input.watchingInbox;
  if (inbox && input.done) return "both";
  if (inbox) return "inbox";
  return input.done ? "done" : null;
}

/** Hands the sound to the shell; without a shell, or when the command fails, nothing happens. */
export function playSound(sound: Sound): void {
  if (!hasShell()) return;
  invoke("play_sound", { sound }).catch(() => undefined);
}
