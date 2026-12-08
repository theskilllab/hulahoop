/** Whether the task list on screen belongs to the workspace on screen. */
export type TaskLoad = { state: "loading" } | { state: "failed"; message: string } | { state: "ready" };

/** The list on screen is the workspace's own. */
export const READY: TaskLoad = { state: "ready" };

/** `listFor` is the workspace whose tasks are loaded, null before the first answer.
 *  An error after the list has landed keeps it ready: the last list stays on screen. */
export function taskLoad(listFor: string | null, workspaceId: string, error: string | null): TaskLoad {
  if (listFor === workspaceId) return READY;
  return error ? { state: "failed", message: error } : { state: "loading" };
}
