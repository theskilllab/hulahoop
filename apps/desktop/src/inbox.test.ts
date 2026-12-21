import { describe, expect, it } from "vitest";
import type { Comment, IssueSummary } from "./api";
import { inboxItems, selectionAfter } from "./inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const pin = (authorType: "agent" | "server" | "human", over: Partial<Comment> = {}): Comment => ({
  id: `c-${authorType}`,
  author: authorType === "agent" ? "Architect" : authorType === "server" ? "server" : "you",
  authorType,
  body: authorType === "agent" ? "Postgres or SQLite?" : "The task reached its turn limit.",
  pinned: true,
  createdAt: minutesAgo(5),
  ...over,
});

const task = (number: number, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "todo",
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

const agent = (name: string) => ({ type: "agent" as const, id: `a-${name}`, name });

describe("inboxItems: what is listed and as what", () => {
  it("lists a blocked task whose pin is an agent's comment as a question raised by that agent", () => {
    const issue = task(1, { status: "blocked", pinnedCommentId: "c-agent", pinnedComment: pin("agent"), assignee: agent("Developer") });
    const [item] = inboxItems([issue]);
    expect(item.kind).toBe("question");
    expect(item.issue.id).toBe("t1");
    expect(item.raisedBy).toBe("Architect");
    expect(item.since).toBe(issue.updatedAt);
  });

  it("lists a blocked task the server stopped as stopped, raised by Hulahoop", () => {
    const issue = task(2, { status: "blocked", pinnedComment: pin("server"), assignee: agent("Developer") });
    expect(inboxItems([issue]).map((item) => [item.kind, item.raisedBy])).toEqual([["stopped", "Hulahoop"]]);
  });

  it("lists a blocked task with no pin as stopped, raised by its assignee or by nobody", () => {
    const assigned = task(3, { status: "blocked", assignee: agent("Developer") });
    const unassigned = task(4, { status: "blocked", updatedAt: minutesAgo(1) });
    expect(inboxItems([assigned, unassigned]).map((item) => [item.issue.key, item.kind, item.raisedBy])).toEqual([
      ["HUL-3", "stopped", "Developer"],
      ["HUL-4", "stopped", null],
    ]);
  });

  it("treats a person's pinned comment on a blocked task as stopped, not a question", () => {
    const issue = task(5, { status: "blocked", pinnedComment: pin("human") });
    expect(inboxItems([issue])[0].kind).toBe("stopped");
  });

  it("lists a task in review as a review, raised by its assignee", () => {
    const issue = task(6, { status: "in_review", assignee: agent("Reviewer"), prNumber: 12 });
    expect(inboxItems([issue]).map((item) => [item.kind, item.raisedBy])).toEqual([["review", "Reviewer"]]);
  });

  it("ignores a question still pinned after the task left Blocked", () => {
    const answered = task(7, { status: "in_progress", pinnedComment: pin("agent") });
    expect(inboxItems([answered])).toEqual([]);
  });

  it("lists nothing for tasks that wait on no person", () => {
    const statuses = ["backlog", "todo", "in_progress", "done", "cancelled"] as const;
    expect(inboxItems(statuses.map((status, index) => task(index + 1, { status })))).toEqual([]);
  });

  it("lists every blocked or in-review task exactly once", () => {
    const issues = [
      task(1, { status: "blocked", pinnedComment: pin("agent") }),
      task(2, { status: "blocked" }),
      task(3, { status: "in_review" }),
      task(4, { status: "todo" }),
    ];
    expect(inboxItems(issues).map((item) => item.issue.id).sort()).toEqual(["t1", "t2", "t3"]);
  });
});

describe("inboxItems: order", () => {
  it("puts questions first, then stopped tasks, then reviews, the longest-waiting first in each", () => {
    const issues = [
      task(1, { status: "in_review", updatedAt: minutesAgo(5) }),
      task(2, { status: "in_review", updatedAt: minutesAgo(50) }),
      task(3, { status: "blocked", updatedAt: minutesAgo(1) }),
      task(4, { status: "blocked", pinnedComment: pin("agent"), updatedAt: minutesAgo(2) }),
      task(5, { status: "blocked", pinnedComment: pin("server"), updatedAt: minutesAgo(30) }),
      task(6, { status: "blocked", pinnedComment: pin("agent"), updatedAt: minutesAgo(90) }),
    ];
    expect(inboxItems(issues).map((item) => `${item.kind}:${item.issue.key}`)).toEqual([
      "question:HUL-6",
      "question:HUL-4",
      "stopped:HUL-5",
      "stopped:HUL-3",
      "review:HUL-2",
      "review:HUL-1",
    ]);
  });

  it("breaks a tie in waiting time by task number", () => {
    const at = minutesAgo(10);
    const issues = [task(9, { status: "in_review", updatedAt: at }), task(3, { status: "in_review", updatedAt: at })];
    expect(inboxItems(issues).map((item) => item.issue.key)).toEqual(["HUL-3", "HUL-9"]);
  });
});

describe("selectionAfter", () => {
  const items = inboxItems([
    task(1, { status: "blocked", pinnedComment: pin("agent"), updatedAt: minutesAgo(30) }),
    task(2, { status: "blocked", updatedAt: minutesAgo(20) }),
    task(3, { status: "in_review", updatedAt: minutesAgo(10) }),
  ]);

  it("keeps the selected item while it is still listed", () => {
    expect(selectionAfter(items, "t2", 1)).toBe("t2");
  });

  it("moves to the item that took the handled one's place", () => {
    const after = items.filter((item) => item.issue.id !== "t1");
    expect(selectionAfter(after, "t1", 0)).toBe("t2");
  });

  it("moves to the last item when the handled one was last", () => {
    const after = items.filter((item) => item.issue.id !== "t3");
    expect(selectionAfter(after, "t3", 2)).toBe("t2");
  });

  it("selects the first item when nothing was selected yet", () => {
    expect(selectionAfter(items, null, 0)).toBe("t1");
  });

  it("selects nothing in an empty inbox", () => {
    expect(selectionAfter([], "t1", 0)).toBeNull();
  });
});

describe("inboxItems: why a stopped task is stuck", () => {
  const stuckReason = {
    text: "A file was left in a version-control conflict.",
    quote: "CONFLICT (content): Merge conflict in Cargo.lock",
    quoteFrom: "setup_log",
    action: "Resume the task to run the turn again.",
    reader: "Jev",
    probability: 0.91,
  };

  it("gives a stopped item the decision model's reason", () => {
    const issue = task(1, { status: "blocked", pinnedComment: pin("server"), stuckReason } as Partial<IssueSummary>);
    const [item] = inboxItems([issue]);
    expect(item.kind).toBe("stopped");
    expect(item.reason).toEqual({ text: stuckReason.text, quote: stuckReason.quote, reader: "Jev" });
  });

  it("gives no reason to a stopped item without one, or to a question", () => {
    const stopped = task(1, { status: "blocked", pinnedComment: pin("server"), stuckReason: null } as Partial<IssueSummary>);
    const question = task(2, { status: "blocked", pinnedComment: pin("agent"), stuckReason } as Partial<IssueSummary>);
    expect(inboxItems([stopped, question]).map((item) => [item.kind, item.reason])).toEqual([
      ["question", null],
      ["stopped", null],
    ]);
  });
});

// Contract (plan D6, Done when 3): a parent blocked only through its sub-tasks
// is not its own Inbox item; its blocked sub-tasks already are. A parent
// blocked on its own account stays listed.
describe("inboxItems: a parent blocked by its sub-tasks", () => {
  const blockedSub = task(192, { status: "blocked", pinnedComment: pin("server"), parent: { id: "t101", key: "HUL-101", priority: "medium" } } as Partial<IssueSummary>);
  const subTasks = [{ id: "t192", key: "HUL-192", title: "Task 192", status: "blocked", assignee: null, currentRun: null }];

  it("lists the blocked sub-task and not its parent", () => {
    const parent = task(101, { status: "blocked", waitsOnSubTasks: true, subTasks } as Partial<IssueSummary>);
    expect(inboxItems([parent, blockedSub]).map((item) => item.issue.key)).toEqual(["HUL-192"]);
  });

  it("still lists a parent blocked on its own account", () => {
    const parent = task(101, { status: "blocked", waitsOnSubTasks: false, pinnedComment: pin("agent"), subTasks } as Partial<IssueSummary>);
    expect(inboxItems([parent, blockedSub]).map((item) => item.issue.key).sort()).toEqual(["HUL-101", "HUL-192"]);
  });
});

// A parent never has a pull request of its own: in review through its
// sub-tasks it is no Inbox item, and the sub-task in review is the one to look at.
describe("inboxItems: a parent in review through its sub-tasks", () => {
  const parentRef = { id: "t101", key: "HUL-101", priority: "medium" };
  const reviewSub = task(266, { status: "in_review", parent: parentRef } as Partial<IssueSummary>);
  const subTasks = [{ id: "t266", key: "HUL-266", title: "Task 266", status: "in_review", assignee: null, currentRun: null }];

  it("lists the sub-task in review and not its parent, as one review", () => {
    const parent = task(101, { status: "in_review", waitsOnSubTasks: false, subTasks } as Partial<IssueSummary>);
    expect(inboxItems([parent, reviewSub]).map((item) => [item.kind, item.issue.key])).toEqual([["review", "HUL-266"]]);
  });

  it("lists only Lumi's question on a parent in review", () => {
    const lumiQuestion = { id: "c-lumi", body: "Which one?", createdAt: minutesAgo(3) };
    const parent = task(101, { status: "in_review", subTasks, lumiQuestion } as Partial<IssueSummary>);
    expect(inboxItems([parent]).map((item) => [item.id, item.kind])).toEqual([["ask:t101", "ask"]]);
  });

  it("still lists a task in review that has no sub-tasks", () => {
    const empty = task(7, { status: "in_review", subTasks: [] } as Partial<IssueSummary>);
    const absent = task(8, { status: "in_review" });
    expect(inboxItems([empty, absent]).map((item) => [item.kind, item.issue.key])).toEqual([
      ["review", "HUL-7"],
      ["review", "HUL-8"],
    ]);
  });
});
