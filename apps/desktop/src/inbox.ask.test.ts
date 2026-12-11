// Contract (HUL-135 D7, Done when 1): a task with an open Lumi question is an
// Inbox item of its own, "ask", with the id `ask:<task id>`, beside any item
// the task's status gives it. A finished task's question is not listed.
import { describe, expect, it } from "vitest";
import type { Comment, IssueSummary } from "./api";
import { inboxItems, selectionAfter } from "./inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const lumiQuestion = (minutes: number) => ({ id: "c-lumi", body: "Should the export include archived tasks?", createdAt: minutesAgo(minutes) });

const agentQuestion: Comment = {
  id: "c-agent",
  author: "Architect",
  authorType: "agent",
  body: "Postgres or SQLite?",
  pinned: true,
  createdAt: minutesAgo(5),
};

const task = (number: number, over: Record<string, unknown> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "todo",
    assignee: null,
    pinnedCommentId: null,
    pinnedComment: null,
    lumiQuestion: null,
    updatedAt: minutesAgo(10),
    moves: [],
    ...over,
  }) as unknown as IssueSummary;

describe("inboxItems: a Lumi question", () => {
  it("lists a task with an open Lumi question as 'ask', raised by Lumi, since the question was asked", () => {
    const issue = task(1, { lumiQuestion: lumiQuestion(30) });
    const items = inboxItems([issue]);
    expect(items).toHaveLength(1);
    const [item] = items;
    expect(item.kind).toBe("ask");
    expect(item.id).toBe("ask:t1");
    expect(item.issue.key).toBe("HUL-1");
    expect(item.raisedBy).toBe("Lumi");
    expect(item.since).toBe((issue as unknown as { lumiQuestion: { createdAt: string } }).lumiQuestion.createdAt);
    expect(item.reason).toBeNull();
  });

  it("keeps the task id as the id of the other kinds", () => {
    const blocked = task(2, { status: "blocked", pinnedComment: agentQuestion });
    expect(inboxItems([blocked]).map((item) => item.id)).toEqual(["t2"]);
  });

  it("gives a blocked task with a Lumi question two items, each with its own id", () => {
    const issue = task(3, { status: "blocked", pinnedComment: agentQuestion, lumiQuestion: lumiQuestion(20) });
    expect(inboxItems([issue]).map((item) => [item.kind, item.id])).toEqual([
      ["question", "t3"],
      ["ask", "ask:t3"],
    ]);
  });

  it("lists no question of a finished task", () => {
    const done = task(4, { status: "done", lumiQuestion: lumiQuestion(20) });
    const cancelled = task(5, { status: "cancelled", lumiQuestion: lumiQuestion(20) });
    expect(inboxItems([done, cancelled])).toEqual([]);
  });

  it("puts Lumi's questions after the agents' questions and before stopped tasks and reviews", () => {
    const issues = [
      task(1, { status: "in_review", updatedAt: minutesAgo(90) }),
      task(2, { status: "blocked", updatedAt: minutesAgo(80) }),
      task(3, { lumiQuestion: lumiQuestion(5) }),
      task(4, { lumiQuestion: lumiQuestion(50) }),
      task(5, { status: "blocked", pinnedComment: agentQuestion, updatedAt: minutesAgo(1) }),
    ];
    expect(inboxItems(issues).map((item) => item.id)).toEqual(["t5", "ask:t4", "ask:t3", "t2", "t1"]);
  });
});

describe("selectionAfter with item ids", () => {
  const items = inboxItems([
    task(1, { status: "blocked", pinnedComment: agentQuestion, lumiQuestion: lumiQuestion(20), updatedAt: minutesAgo(30) }),
    task(2, { status: "in_review", updatedAt: minutesAgo(10) }),
  ]);

  it("keeps a selected Lumi question by its own id", () => {
    expect(selectionAfter(items, "ask:t1", 0)).toBe("ask:t1");
  });

  it("moves from an answered Lumi question to the item in its place, not to its task's other item", () => {
    const after = items.filter((item) => item.id !== "ask:t1");
    expect(selectionAfter(after, "ask:t1", 1)).toBe("t2");
  });

  it("returns item ids, not task ids", () => {
    const onlyAsk = inboxItems([task(7, { lumiQuestion: lumiQuestion(5) })]);
    expect(selectionAfter(onlyAsk, null, 0)).toBe("ask:t7");
  });
});
