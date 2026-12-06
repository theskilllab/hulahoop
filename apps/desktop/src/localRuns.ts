import { invoke, type Connection } from "./api";

/**
 * Asked of the app's own server, whatever server the app is connected to: an
 * update replaces that server, so a run on it would be cut off.
 */
const RUNNING = "query { runnerCapacity { running } }";

interface Answer {
  data?: { runnerCapacity: { running: number } | null } | null;
  errors?: unknown[];
}

/**
 * Whether a run is active on the server that came with the app. When this
 * machine runs no such server, nothing can be cut off. When it runs one that
 * cannot be asked, the answer is true: an update is never installed under a
 * run it could not rule out.
 */
export async function localRunActive(): Promise<boolean> {
  let local: Connection;
  try {
    local = await invoke<Connection>("connection");
  } catch {
    return false;
  }
  try {
    const response = await fetch(`${local.url}/graphql`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${local.token}` },
      body: JSON.stringify({ query: RUNNING }),
    });
    const answer = (await response.json()) as Answer;
    if (answer.errors?.length || !answer.data) return true;
    return (answer.data.runnerCapacity?.running ?? 0) > 0;
  } catch {
    return true;
  }
}
