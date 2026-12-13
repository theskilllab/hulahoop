import { invoke, type Connection } from "./api";
import { isMobileShell } from "./shell";

/**
 * Asked of the app's own server, whatever server the app is connected to: an
 * update replaces that server, so a run on it would be cut off.
 */
const RUNNING = "query { runnerCapacity { running } }";
/** A hung server must not leave the banner at "checking". */
const TIMEOUT_MS = 5000;

interface Answer {
  data?: { runnerCapacity: { running: number } | null } | null;
  errors?: unknown[];
}

/** What the app's own server says about runs; "unreachable" means it could not be asked. */
export type LocalRuns = "idle" | "active" | "unreachable";

/**
 * Whether a run is active on the server that came with the app. When this
 * machine runs no such server, nothing can be cut off. A server that cannot be
 * asked is its own answer: it is not taken for an active run, and the person
 * decides whether to install anyway.
 */
export async function localRuns(): Promise<LocalRuns> {
  // A phone never runs a server of its own.
  if (isMobileShell()) return "idle";
  let local: Connection;
  try {
    local = await invoke<Connection>("connection");
  } catch {
    return "idle";
  }
  try {
    const response = await fetch(`${local.url}/graphql`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${local.token}` },
      body: JSON.stringify({ query: RUNNING }),
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    const answer = (await response.json()) as Answer;
    if (answer.errors?.length || !answer.data) return "unreachable";
    return (answer.data.runnerCapacity?.running ?? 0) > 0 ? "active" : "idle";
  } catch {
    return "unreachable";
  }
}
