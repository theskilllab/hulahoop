import type { Comment, Issue } from "./api";

/** Where a question or blocked reason stands: waiting, answered, or let go without an answer. */
export type AskState = "open" | "answered" | "closed";

/** What a comment is in its thread, which decides how it is drawn. */
export type CommentRole =
  | { kind: "question"; state: AskState; answerId: string | null }
  | { kind: "reason"; state: AskState; answerId: string | null }
  | { kind: "answer"; question: Comment }
  | { kind: "reply"; to: Comment }
  | { kind: "plain" };

/**
 * The role of every comment of a task, by comment id. A question or reason is
 * known by `pinned` and its author, which never change; the task's pin only
 * says it is open while the task is blocked, because the server keeps the pin
 * after the answer until the next run reads it.
 */
export function commentRoles(issue: Pick<Issue, "status" | "pinnedCommentId" | "comments">): Map<string, CommentRole> {
  const byId = new Map(issue.comments.map((comment) => [comment.id, comment]));
  const firstAnswer = new Map<string, Comment>();
  for (const comment of issue.comments) {
    const asked = comment.answersCommentId ? byId.get(comment.answersCommentId) : undefined;
    if (!asked) continue;
    const known = firstAnswer.get(asked.id);
    if (!known || comment.createdAt < known.createdAt) firstAnswer.set(asked.id, comment);
  }

  const roles = new Map<string, CommentRole>();
  for (const comment of issue.comments) {
    const repliedTo = comment.repliesToCommentId ? byId.get(comment.repliesToCommentId) : undefined;
    if (repliedTo) {
      roles.set(comment.id, { kind: "reply", to: repliedTo });
      continue;
    }
    const asked = comment.answersCommentId ? byId.get(comment.answersCommentId) : undefined;
    if (asked) {
      roles.set(comment.id, { kind: "answer", question: asked });
      continue;
    }
    const kind = askKind(comment);
    if (!kind) {
      roles.set(comment.id, { kind: "plain" });
      continue;
    }
    const answer = firstAnswer.get(comment.id) ?? null;
    const open = issue.status === "blocked" && issue.pinnedCommentId === comment.id;
    const state: AskState = answer ? "answered" : open ? "open" : "closed";
    roles.set(comment.id, { kind, state, answerId: answer?.id ?? null });
  }
  return roles;
}

/**
 * The comment the task's open card shows, which the activity list leaves out
 * so it is on screen once. The pin alone is not enough: the server keeps it on
 * an answered question until the next run reads it, and a parent waiting on its
 * sub-tasks shows their card instead.
 */
export function openCardComment(issue: Pick<Issue, "status" | "pinnedCommentId" | "comments" | "waitsOnSubTasks">): Comment | null {
  if (issue.status !== "blocked" || issue.waitsOnSubTasks) return null;
  return issue.comments.find((comment) => comment.id === issue.pinnedCommentId) ?? null;
}

/**
 * `entries`, newest first, with each reply moved to directly after the comment
 * it answers, so it reads as part of that comment. Several replies to one
 * comment keep their order; a reply whose comment is not in the list, and
 * every other entry, keep their place. The list given is not changed.
 */
export function underTheirComments<E extends { comment?: Comment }>(entries: E[]): E[] {
  const listed = new Set(entries.flatMap((entry) => (entry.comment ? [entry.comment.id] : [])));
  const repliesTo = new Map<string, E[]>();
  for (const entry of entries) {
    const to = entry.comment?.repliesToCommentId;
    if (to && listed.has(to)) repliesTo.set(to, [...(repliesTo.get(to) ?? []), entry]);
  }
  const placed: E[] = [];
  const place = (entry: E) => {
    placed.push(entry);
    for (const reply of (entry.comment && repliesTo.get(entry.comment.id)) || []) place(reply);
  };
  for (const entry of entries) {
    const to = entry.comment?.repliesToCommentId;
    if (!(to && listed.has(to))) place(entry);
  }
  return placed;
}

function askKind(comment: Comment): "question" | "reason" | null {
  if (!comment.pinned) return null;
  if (comment.authorType === "agent") return "question";
  if (comment.authorType === "server") return "reason";
  return null;
}

/** What the person wrote, without the quoted question the server stores in front of it. */
export function answerText(answer: Comment, question: Comment): string {
  const prefix = `Answer to "${question.body}":\n\n`;
  return answer.body.startsWith(prefix) ? answer.body.slice(prefix.length) : answer.body;
}
