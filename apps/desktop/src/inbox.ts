import type { IssueSummary, PullRequest } from "./api";

/** Why an item waits for a person. */
export type InboxKind = "question" | "stopped" | "review";

/** Why a stopped task is stuck, as the decision model read its failed run. */
export interface InboxReason {
  text: string;
  quote: string;
  /** Who read it, such as "Jev". */
  reader: string;
}

/** One task waiting for a person, as the Inbox lists it. */
export interface InboxItem {
  issue: IssueSummary;
  kind: InboxKind;
  /** Who put it in front of a person; null when nobody can be named. */
  raisedBy: string | null;
  /** Since when it has waited. */
  since: string;
  /** The decision model's reading, for a stopped task that has one. */
  reason: InboxReason | null;
}

const KIND_ORDER: InboxKind[] = ["question", "stopped", "review"];

function kindOf(issue: IssueSummary): InboxKind | null {
  if (issue.status === "in_review") return "review";
  if (issue.status !== "blocked") return null;
  // A parent blocked through its sub-tasks has nothing to answer; the sub-tasks are listed themselves.
  if (issue.waitsOnSubTasks) return null;
  // The pin only counts while the task is blocked: an answered question stays pinned until the next run reads it.
  return issue.pinnedComment?.authorType === "agent" ? "question" : "stopped";
}

function raisedBy(issue: IssueSummary, kind: InboxKind): string | null {
  if (kind === "question") return issue.pinnedComment?.author ?? null;
  if (kind === "stopped" && issue.pinnedComment?.authorType === "server") return "Hulahoop";
  return issue.assignee?.name ?? null;
}

function reasonOf(issue: IssueSummary, kind: InboxKind): InboxReason | null {
  const reason = issue.stuckReason;
  if (kind !== "stopped" || !reason) return null;
  return { text: reason.text, quote: reason.quote, reader: reason.reader };
}

/** What waits for a person, in the order the Inbox lists it. */
export function inboxItems(issues: IssueSummary[]): InboxItem[] {
  const items: InboxItem[] = [];
  for (const issue of issues) {
    const kind = kindOf(issue);
    if (kind) {
      items.push({ issue, kind, raisedBy: raisedBy(issue, kind), since: issue.updatedAt, reason: reasonOf(issue, kind) });
    }
  }
  return items.sort(
    (a, b) =>
      KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind) ||
      Date.parse(a.since) - Date.parse(b.since) ||
      a.issue.number - b.issue.number,
  );
}

/** The id to select: `wanted` if still listed, else the item at `lastIndex` (clamped), else null. */
export function selectionAfter(items: InboxItem[], wanted: string | null, lastIndex: number): string | null {
  if (items.length === 0) return null;
  if (items.some((item) => item.issue.id === wanted)) return wanted;
  return items[Math.min(Math.max(lastIndex, 0), items.length - 1)].issue.id;
}

/** The open pull request of a task in review: the one it names, else the first linked to it. */
export function pullRequestOf(prs: PullRequest[], issue: IssueSummary): PullRequest | null {
  const linked = prs.filter((pr) => pr.issue?.id === issue.id);
  return linked.find((pr) => pr.number === issue.prNumber) ?? linked[0] ?? null;
}
