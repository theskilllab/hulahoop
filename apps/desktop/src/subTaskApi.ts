import { gql } from "./api";

/** A task as the sub-task mutations name it. */
export interface TaskRef {
  id: string;
  key: string;
}

/** Makes a sub-task of `parentId` from a title alone; the server gives it the parent's project,
 *  priority and milestone and puts it last in the order. */
export async function createSubTask(parentId: string, title: string): Promise<TaskRef> {
  const data = await gql<{ createSubTask: TaskRef }>(
    `mutation ($parentId: UUID!, $title: String!) { createSubTask(parentId: $parentId, title: $title) { id key } }`,
    { parentId, title },
  );
  return data.createSubTask;
}

/** Makes an existing task a sub-task of `parentId`. `movedFrom` is the parent it was taken from. */
export async function linkSubTask(parentId: string, issueId: string): Promise<{ issue: TaskRef; movedFrom: TaskRef | null }> {
  const data = await gql<{ linkSubTask: { issue: TaskRef; movedFrom: TaskRef | null } }>(
    `mutation ($parentId: UUID!, $issueId: UUID!) { linkSubTask(parentId: $parentId, issueId: $issueId) { issue { id key } movedFrom { id key } } }`,
    { parentId, issueId },
  );
  return data.linkSubTask;
}

/** Takes a sub-task out of its parent; it becomes a task of its own. */
export async function detachSubTask(issueId: string): Promise<void> {
  await gql(`mutation ($issueId: UUID!) { detachSubTask(issueId: $issueId) { id } }`, { issueId });
}

/** Sets the order of a parent's sub-tasks; `issueIds` is the whole new order. */
export async function reorderSubTasks(parentId: string, issueIds: string[]): Promise<void> {
  await gql(`mutation ($parentId: UUID!, $issueIds: [UUID!]!) { reorderSubTasks(parentId: $parentId, issueIds: $issueIds) { id } }`, {
    parentId,
    issueIds,
  });
}

/** Undoes a sub-task just created. The server cannot delete a task, so it is detached and cancelled. */
export async function undoCreatedSubTask(issueId: string): Promise<void> {
  await detachSubTask(issueId);
  await gql(`mutation ($id: UUID!, $reason: String!) { abandonIssue(issueId: $id, reason: $reason) { id status } }`, {
    id: issueId,
    reason: "Added by mistake",
  });
}
