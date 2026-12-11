import { describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "../api";
import { subTaskMenuItems } from "./taskMenus";

// Contract (plan "long labels in the shared context menu end in an ellipsis",
// `screens/taskMenus.ts`): a sub-task row carries its key, status and assignee
// as a lead that is never cut, its title as the label that may be cut, and the
// title again as the row's tooltip. What the menu lists and its order stay.

const sub = (key: string, status: string, over: Partial<SubTaskSummary> = {}): SubTaskSummary =>
  ({ id: `id-${key}`, key, title: `Invented title of ${key}`, status, assignee: null, currentRun: null, ...over }) as SubTaskSummary;

const parent = (subs: SubTaskSummary[]): IssueSummary =>
  ({ id: "id-PAR-1", key: "PAR-1", title: "Parent", status: "todo", priority: "medium", projectId: null, labels: [], subTasks: subs }) as unknown as IssueSummary;

const titles: Record<string, string> = { in_progress: "In progress", done: "Done" };
const statusTitle = (status: string) => titles[status] ?? status;

describe("subTaskMenuItems", () => {
  const subs = [sub("PAR-2", "in_progress", { assignee: { type: "agent", id: "a1", name: "Ada" } }), sub("PAR-3", "done")];

  it("gives each sub-task a lead, its title as the label and the title as the tooltip", () => {
    const items = subTaskMenuItems(parent(subs), statusTitle, () => {});
    expect(items[1]).toMatchObject({ lead: "PAR-2 · In progress · Ada · ", label: "Invented title of PAR-2", title: "Invented title of PAR-2" });
    expect(items[2]).toMatchObject({ lead: "PAR-3 · Done · Unassigned · ", label: "Invented title of PAR-3", title: "Invented title of PAR-3" });
  });

  it("keeps the heading first and the separator and Open KEY last", () => {
    const items = subTaskMenuItems(parent(subs), statusTitle, () => {});
    expect(items).toHaveLength(5);
    expect(items[0]).toEqual({ heading: "Sub-tasks of PAR-1 · 1 of 2 done" });
    expect(items[3]).toBe("separator");
    expect(items[4]).toMatchObject({ label: "Open PAR-1" });
    expect(items[4]).not.toHaveProperty("lead");
    expect(items[4]).not.toHaveProperty("title");
  });

  it("a row still opens its sub-task", () => {
    const onOpen = vi.fn();
    const items = subTaskMenuItems(parent(subs), statusTitle, onOpen);
    const row = items[2];
    if (row === "separator" || "heading" in row) throw new Error("expected an action row");
    row.onSelect();
    expect(onOpen).toHaveBeenCalledWith("id-PAR-3");
  });
});
