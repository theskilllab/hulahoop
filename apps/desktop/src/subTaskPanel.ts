import type { IssueSummary } from "./api";

/** One row of the add-or-link field's list: create a task from the text, or link one the app holds. */
export type Suggestion =
  | { kind: "new"; title: string }
  | {
      kind: "link";
      task: IssueSummary;
      /** A task with sub-tasks of its own cannot become a sub-task: sub-tasks are one level deep. */
      off: boolean;
      tag: string | null;
    };

/** How many existing tasks the field offers at most. */
const MAX_LINKS = 6;

const isOpen = (status: string) => status !== "done" && status !== "cancelled";

/** What the add-or-link field offers for `query` on `parent`: "Create" first, unless a task's key
 *  is the query, then up to six open tasks matching by key or title, the parent's project first. */
export function suggestions(query: string, parent: { id: string; projectId: string | null }, issues: IssueSummary[]): Suggestion[] {
  const q = query.trim();
  if (!q) return [];
  const needle = q.toLowerCase();
  const matches = (task: IssueSummary) => task.key.toLowerCase().includes(needle) || task.title.toLowerCase().includes(needle);
  const candidates = issues
    .filter((task) => task.id !== parent.id && task.parent?.id !== parent.id && isOpen(task.status) && matches(task))
    .sort((a, b) => Number(a.projectId !== parent.projectId) - Number(b.projectId !== parent.projectId))
    .slice(0, MAX_LINKS);
  const links: Suggestion[] = candidates.map((task) => {
    const off = (task.subTasks?.length ?? 0) > 0;
    const tag = off ? "has sub-tasks" : task.parent ? `in ${task.parent.key}` : null;
    return { kind: "link", task, off, tag };
  });
  const exactKey = candidates.some((task) => task.key.toLowerCase() === needle);
  return exactKey ? links : [{ kind: "new", title: q }, ...links];
}

/** `ids` with `id` moved to place `to`, which is pulled back into the list when it falls outside. */
export function moveTo(ids: string[], id: string, to: number): string[] {
  const rest = ids.filter((each) => each !== id);
  const at = Math.max(0, Math.min(to, rest.length));
  return [...rest.slice(0, at), id, ...rest.slice(at)];
}

/** The toast for a parent moved to `target`, which moves its sub-tasks: the parent ends in `now`, the
 *  status they give it, and falls short of `target` when some of them had started. */
export function parentMoved(key: string, target: string, now: string, title: (status: string) => string): string {
  if (now === target) return `${key}: sub-tasks moved to ${title(target)}`;
  return `${key} stays ${title(now)}: its sub-tasks that have started were left where they are`;
}

/** The menu's wording for a parent's move, which moves its sub-tasks; null for a move a parent does not have. */
export function parentMoveLabel(status: string): string | null {
  if (status === "todo") return "Move sub-tasks to To do";
  if (status === "backlog") return "Return unstarted sub-tasks to Backlog";
  return null;
}

/** The sentence to show for a failure: the server's refusal, or whatever was thrown. */
export function errorText(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/** A toast's Undo: runs `steps`, then reloads; a failure is reported, never thrown. */
export function undoThen(steps: () => Promise<unknown>, onChanged: () => void | Promise<void>, onError: (message: string) => void) {
  return async () => {
    try {
      await steps();
      await onChanged();
    } catch (cause) {
      onError(errorText(cause));
    }
  };
}
