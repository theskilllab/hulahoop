/**
 * HUL-38: proposed tasks are Inbox entries beside the task items. Task items
 * come first so dozens of proposals never bury a question; proposals follow,
 * oldest first, and the "proposed" filter shows only them.
 */
import { describe, expect, it } from "vitest";
import type { IssueSummary } from "./api";
import { entryId, inboxEntries, selectionAfter, type InboxEntry } from "./inbox";
import type { TaskProposal } from "./proposals";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const task = (number: number, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "in_review",
    priority: "medium",
    projectId: "p1",
    milestoneId: null,
    dueDate: null,
    assignee: null,
    currentRun: null,
    blockedBy: null,
    pinnedCommentId: null,
    pinnedComment: null,
    updatedAt: minutesAgo(10),
    moves: [],
    ...over,
  }) as unknown as IssueSummary;

const proposal = (id: string, createdAt: string): TaskProposal => ({
  id,
  title: `Proposal ${id}`,
  body: "What to do.",
  reason: "Seen while reviewing.",
  state: "open",
  createdAt,
  projectId: "p1",
  proposedBy: "Reviewer",
  fromTask: { id: "t9", key: "HUL-9", title: "Task 9" },
  task: null,
});

const ids = (entries: InboxEntry[]) => entries.map(entryId);

describe("inboxEntries", () => {
  const issues = [task(1, { updatedAt: minutesAgo(1) }), task(2, { status: "todo" })];
  // Newest first, as the server returns them.
  const proposals = [proposal("p-new", minutesAgo(5)), proposal("p-old", minutesAgo(50)), proposal("p-mid", minutesAgo(20))];

  it("lists every task item first, then proposals oldest first", () => {
    expect(ids(inboxEntries(issues, proposals, "all"))).toEqual(["t1", "p-old", "p-mid", "p-new"]);
  });

  it("lists only proposals under the proposed filter", () => {
    const entries = inboxEntries(issues, proposals, "proposed");
    expect(ids(entries)).toEqual(["p-old", "p-mid", "p-new"]);
    expect(entries.every((entry) => entry.kind === "proposal")).toBe(true);
  });

  it("dates a proposal entry by when it was proposed", () => {
    const [entry] = inboxEntries([], [proposal("p1", "2026-12-01T09:00:00Z")], "all");
    expect(entry).toMatchObject({ kind: "proposal", since: "2026-12-01T09:00:00Z" });
    expect(entry.kind === "proposal" && entry.proposal.title).toBe("Proposal p1");
  });

  it("orders proposals made at the same moment by id", () => {
    const at = minutesAgo(3);
    expect(ids(inboxEntries([], [proposal("p-b", at), proposal("p-a", at)], "all"))).toEqual(["p-a", "p-b"]);
  });

  it("leaves the task items as inboxItems lists them", () => {
    const entries = inboxEntries(issues, [], "all");
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "review", issue: { id: "t1" } });
  });
});

describe("selectionAfter across proposals", () => {
  const entries = inboxEntries(
    [task(1)],
    [proposal("p1", minutesAgo(30)), proposal("p2", minutesAgo(20)), proposal("p3", minutesAgo(10))],
    "all",
  );

  it("keeps a selected proposal while it is listed", () => {
    expect(selectionAfter(entries, "p2", 2)).toBe("p2");
  });

  it("moves to the next proposal when the open one leaves", () => {
    const after = entries.filter((entry) => entryId(entry) !== "p2");
    expect(selectionAfter(after, "p2", 2)).toBe("p3");
  });
});
