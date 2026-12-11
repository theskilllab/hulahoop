/** What became of a task that left the app's list. */
import { gql } from "./api";

/** The task's status, or null when the task is gone. */
export async function loadIssueStatus(id: string): Promise<string | null> {
  const data = await gql<{ issue: { id: string; status: string } | null }>(
    "query ($id: UUID!) { issue(id: $id) { id status } }",
    { id },
  );
  return data.issue?.status ?? null;
}
