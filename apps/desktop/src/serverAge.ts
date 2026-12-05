import { useSyncExternalStore } from "react";

/**
 * The server's own wording when it is asked for a field, argument or type it
 * does not have. Anchored to the start so a resolver error that only quotes
 * these words does not count.
 */
const UNKNOWN_AT_START = /^Unknown (field|argument|type) "/;
/** The same rejection for a field inside an input object written in the document. */
const UNKNOWN_INPUT_FIELD = /\bunknown field "[^"]*" of type "/;

const TOO_OLD = "this server is older than the app needs.";

let outdated = false;
const listeners = new Set<() => void>();

/** True when any of the server's error messages says it does not know something the app asked for. */
export function unknownToServer(messages: readonly string[]): boolean {
  return messages.some(
    (message) =>
      UNKNOWN_AT_START.test(message) || UNKNOWN_INPUT_FIELD.test(message),
  );
}

/** What a screen shows in place of the server's text. `document` is the GraphQL text sent. */
export function outdatedMessage(document: string): string {
  const verb = document.trimStart().startsWith("mutation") ? "save" : "load";
  return `Could not ${verb}: ${TOO_OLD}`;
}

const NO_SCREENS: readonly string[] = [];
let screens = NO_SCREENS;

function notify(): void {
  for (const listener of [...listeners]) listener();
}

/**
 * Raises the flag; raising it again without screens notifies no one. `affected` names
 * the screens that need what the server lacks; it replaces the names stored
 * before, and a report without it keeps them.
 */
export function reportOutdated(affected?: readonly string[]): void {
  const renamed = affected !== undefined;
  if (renamed) screens = affected.length === 0 ? NO_SCREENS : [...affected];
  if (outdated && !renamed) return;
  outdated = true;
  notify();
}

/** Lowers the flag: the app is talking to a server again. Does nothing when it is down. */
export function clearOutdated(): void {
  if (!outdated && screens === NO_SCREENS) return;
  outdated = false;
  screens = NO_SCREENS;
  notify();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Whether a request was rejected for asking more than this server has. */
export function useOutdated(): boolean {
  return useSyncExternalStore(subscribe, () => outdated);
}

/** The screens named by the last report that named any; empty when none did. */
export function useOutdatedScreens(): readonly string[] {
  return useSyncExternalStore(subscribe, () => screens);
}
