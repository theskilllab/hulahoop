// The server decides what to push from the same rule the Inbox lists by, and
// both sides are held to `fixtures/inbox-rule.json`: a case changed for one
// side fails the other until both agree again.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { IssueSummary } from "./api";
import { inboxItems } from "./inbox";

interface RuleCase {
  name: string;
  task: { status: string; pinned_author: string | null; waits_on_sub_tasks: boolean; has_sub_tasks: boolean; lumi_question: boolean };
  items: { id: "task" | "ask"; kind: string }[];
}

const FIXTURE = resolve(__dirname, "../../../fixtures/inbox-rule.json");
const { cases } = JSON.parse(readFileSync(FIXTURE, "utf8")) as { cases: RuleCase[] };

const at = "2026-12-21T09:00:00Z";

function issueOf(rule: RuleCase["task"]): IssueSummary {
  const pin = rule.pinned_author;
  return {
    id: "t1",
    key: "HUL-1",
    number: 1,
    title: "Task 1",
    status: rule.status,
    assignee: null,
    pinnedCommentId: pin ? "c1" : null,
    pinnedComment: pin ? { id: "c1", author: pin, authorType: pin, body: "Why?", pinned: true, createdAt: at } : null,
    lumiQuestion: rule.lumi_question ? { id: "c2", body: "Which one?", createdAt: at } : null,
    waitsOnSubTasks: rule.waits_on_sub_tasks,
    subTasks: rule.has_sub_tasks ? [{ id: "t2", key: "HUL-2", title: "Task 2", status: rule.status, assignee: null, currentRun: null }] : [],
    updatedAt: at,
    moves: [],
  } as unknown as IssueSummary;
}

describe("inboxItems against the shared rule", () => {
  it("reads every case of the fixture", () => {
    expect(cases.length).toBeGreaterThanOrEqual(16);
  });

  it.each(cases.map((rule) => [rule.name, rule] as const))("%s", (_name, rule) => {
    // Compared as sets, as the server's test does: the Inbox orders its items, the rule does not.
    const expected = rule.items.map((item) => `${item.id === "ask" ? "ask:t1" : "t1"} ${item.kind}`).sort();
    expect(inboxItems([issueOf(rule.task)]).map((item) => `${item.id} ${item.kind}`).sort()).toEqual(expected);
  });
});
