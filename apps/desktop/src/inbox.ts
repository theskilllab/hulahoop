import type { IssueSummary, PullRequest } from "./api";
import type { TaskProposal } from "./proposals";

/** Why an item waits for a person. */
export type InboxKind = "question" | "ask" | "stopped" | "review";

/** Why a stopped task is stuck, as the decision model read its failed run. */
export interface InboxReason {
  text: string;
  quote: string;
  /** Who read it, such as "Jev". */
  reader: string;
}

/** One thing waiting for a person on a task, as the Inbox lists it. */
export interface InboxItem {
  /** The task's id, or `ask:<task id>` for Lumi's question: a task can wait on both. */
  id: string;
  issue: IssueSummary;
  kind: InboxKind;
  /** Who put it in front of a person; null when nobody can be named. */
  raisedBy: string | null;
  /** Since when it has waited. */
  since: string;
  /** The decision model's reading, for a stopped task that has one. */
  reason: InboxReason | null;
}

const KIND_ORDER: InboxKind[] = ["question", "ask", "stopped", "review"];

function kindOf(issue: IssueSummary): InboxKind | null {
  // A parent has no pull request of its own; its sub-tasks in review are listed themselves.
  if (issue.status === "in_review") return (issue.subTasks?.length ?? 0) > 0 ? null : "review";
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

/** Lumi's open question on a task as an item; a finished task's question is not offered. */
function lumiAsks(issue: IssueSummary): InboxItem | null {
  const question = issue.lumiQuestion;
  if (!question || issue.status === "done" || issue.status === "cancelled") return null;
  return { id: `ask:${issue.id}`, issue, kind: "ask", raisedBy: "Lumi", since: question.createdAt, reason: null };
}

/** What waits for a person, in the order the Inbox lists it. */
export function inboxItems(issues: IssueSummary[]): InboxItem[] {
  const items: InboxItem[] = [];
  for (const issue of issues) {
    const kind = kindOf(issue);
    if (kind) {
      items.push({ id: issue.id, issue, kind, raisedBy: raisedBy(issue, kind), since: issue.updatedAt, reason: reasonOf(issue, kind) });
    }
    const ask = lumiAsks(issue);
    if (ask) items.push(ask);
  }
  return items.sort(
    (a, b) =>
      KIND_ORDER.indexOf(a.kind) - KIND_ORDER.indexOf(b.kind) ||
      Date.parse(a.since) - Date.parse(b.since) ||
      a.issue.number - b.issue.number,
  );
}

/** A task an agent proposed, as the Inbox lists it beside the task items. */
export interface ProposalEntry {
  kind: "proposal";
  proposal: TaskProposal;
  /** When it was proposed. */
  since: string;
}

/** One row of the Inbox: a task that waits, or a proposed task. */
export type InboxEntry = InboxItem | ProposalEntry;

/** Which rows the Inbox shows: everything, or only proposed tasks. */
export type InboxFilter = "all" | "proposed";

/** The id a row is selected and checked by. */
export const entryId = (entry: InboxEntry) => (entry.kind === "proposal" ? entry.proposal.id : entry.id);

/**
 * The Inbox's rows. Task items come first, so dozens of proposals never bury a
 * question; proposals follow, newest first, since a fresh suggestion is the
 * likeliest still to matter.
 */
export function inboxEntries(issues: IssueSummary[], proposals: TaskProposal[], filter: InboxFilter): InboxEntry[] {
  const items = filter === "proposed" ? [] : inboxItems(issues);
  const proposed = [...proposals]
    .sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt) || b.id.localeCompare(a.id))
    .map((proposal): ProposalEntry => ({ kind: "proposal", proposal, since: proposal.createdAt }));
  return [...items, ...proposed];
}

/** The id to select: `wanted` if still listed, else the entry at `lastIndex` (clamped), else null. */
export function selectionAfter(entries: InboxEntry[], wanted: string | null, lastIndex: number): string | null {
  if (entries.length === 0) return null;
  if (entries.some((entry) => entryId(entry) === wanted)) return wanted;
  return entryId(entries[Math.min(Math.max(lastIndex, 0), entries.length - 1)]);
}

/** The open pull request of a task in review: the one it names, else the first linked to it. */
export function pullRequestOf(prs: PullRequest[], issue: IssueSummary): PullRequest | null {
  const linked = prs.filter((pr) => pr.issue?.id === issue.id);
  return linked.find((pr) => pr.number === issue.prNumber) ?? linked[0] ?? null;
}
