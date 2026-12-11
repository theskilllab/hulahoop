// Contract (HUL-135): the menu bar's "Waiting on you" names a Lumi question
// in the Inbox's words.
import { describe, expect, it } from "vitest";
import type { IssueSummary } from "./api";
import { statusSummary } from "./statusMenu";

describe("statusSummary: a Lumi question", () => {
  it("lists it as 'Lumi asks'", () => {
    const asked = {
      id: "t4",
      key: "HUL-4",
      number: 4,
      title: "Export tasks",
      status: "todo",
      pinnedComment: null,
      assignee: null,
      updatedAt: "2026-12-01T00:00:00Z",
      lumiQuestion: { id: "c-lumi", body: "Archived too?", createdAt: "2026-12-01T00:00:00Z" },
    } as unknown as IssueSummary;
    const summary = statusSummary({ issues: [asked], runs: [], agents: [], milestones: [], report: null, today: new Date(2026, 11, 15) });
    const waiting = summary.sections.find((section) => section.heading.startsWith("Waiting on you"))!;
    expect(waiting.heading).toBe("Waiting on you · 1");
    expect(waiting.rows.map((row) => row.label)).toEqual(["HUL-4 · Lumi asks"]);
  });
});
