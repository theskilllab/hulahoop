/**
 * The status pills of the phone's task list: Active (every task shown) first,
 * then one per board column with its count; picking one narrows the list.
 */
import { describe, expect, it } from "vitest";
import type { IssueSummary } from "./api";
import type { Column } from "./components/TaskBoard";
import { applyStatusFilter, statusPills } from "./taskStatusFilter";

const COLUMNS: Column[] = [
  { status: "todo", title: "To do", owner: "human" },
  { status: "in_progress", title: "In progress", owner: "agent" },
  { status: "in_review", title: "In review", owner: "human" },
];

const task = (id: string, status: string) => ({ id, status }) as unknown as IssueSummary;

const SHOWN = [task("a", "todo"), task("b", "in_progress"), task("c", "todo"), task("d", "in_review"), task("e", "todo")];

describe("statusPills", () => {
  it("offers Active with every task shown, then each column with its count, in the board's order", () => {
    expect(statusPills(SHOWN, COLUMNS)).toEqual([
      { status: null, label: "Active", count: 5 },
      { status: "todo", label: "To do", count: 3 },
      { status: "in_progress", label: "In progress", count: 1 },
      { status: "in_review", label: "In review", count: 1 },
    ]);
  });

  it("names a column as the workflow does", () => {
    const columns: Column[] = [{ status: "todo", title: "Up next", owner: "human" }];
    expect(statusPills([task("a", "todo")], columns)[1]).toEqual({ status: "todo", label: "Up next", count: 1 });
  });

  it("offers no pill for a status the board has no column for", () => {
    const pills = statusPills([...SHOWN, task("f", "backlog")], COLUMNS);
    expect(pills.map((pill) => pill.status)).not.toContain("backlog");
    expect(pills[0]).toEqual({ status: null, label: "Active", count: 6 });
  });
});

describe("applyStatusFilter", () => {
  it("keeps every task for Active", () => {
    expect(applyStatusFilter(SHOWN, null)).toEqual(SHOWN);
  });

  it("keeps only the tasks of the chosen status, in their order", () => {
    expect(applyStatusFilter(SHOWN, "todo").map((issue) => issue.id)).toEqual(["a", "c", "e"]);
  });
});
