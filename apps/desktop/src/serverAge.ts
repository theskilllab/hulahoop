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

function publish(next: boolean): void {
  if (next === outdated) return;
  outdated = next;
  for (const listener of [...listeners]) listener();
}

/** Raises the flag. Raising it twice notifies listeners once. */
export function reportOutdated(): void {
  publish(true);
}

/** Lowers the flag: the app is talking to a server again. Does nothing when it is down. */
export function clearOutdated(): void {
  publish(false);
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
