import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "./api";
import { SUBS_KEY, TICKS_MAX, barParts, blockedSubTasks, focusSubTaskAdd, hasSubTasks, menuLead, menuLine, readMode, rollUp, topLevelOf } from "./subTasks";

// Contract (plan HUL-121, `subTasks.ts`): the pure parts of the Parents | Flat
// switch and of the marker on a parent's card and row.

const sub = (key: string, status: string, over: Partial<SubTaskSummary> = {}): SubTaskSummary =>
  ({ id: `id-${key}`, key, title: `Title ${key}`, status, assignee: null, currentRun: null, ...over }) as SubTaskSummary;

const task = (key: string, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({ id: key, key, title: key, status: "todo", priority: "medium", projectId: null, labels: [], ...over }) as unknown as IssueSummary;

beforeEach(() => localStorage.clear());

describe("readMode", () => {
  it("stores under hulahoop.tasks.subs", () => {
    expect(SUBS_KEY).toBe("hulahoop.tasks.subs");
  });

  it("is Parents when nothing is stored", () => {
    expect(readMode()).toBe("parents");
  });

  it("is Flat only when flat is stored", () => {
    localStorage.setItem(SUBS_KEY, "flat");
    expect(readMode()).toBe("flat");
    localStorage.setItem(SUBS_KEY, "parents");
    expect(readMode()).toBe("parents");
    localStorage.setItem(SUBS_KEY, "something else");
    expect(readMode()).toBe("parents");
  });
});

describe("hasSubTasks", () => {
  it("is false when no task has a parent or sub-tasks, including when the fields are missing", () => {
    expect(hasSubTasks([])).toBe(false);
    expect(hasSubTasks([task("A-1"), task("A-2", { parent: null, subTasks: [] })])).toBe(false);
  });

  it("is true when a task is a parent", () => {
    expect(hasSubTasks([task("A-1"), task("A-2", { subTasks: [sub("A-3", "todo")] })])).toBe(true);
  });

  it("is true when a task is a sub-task", () => {
    expect(hasSubTasks([task("A-1"), task("A-3", { parent: { id: "A-2", key: "A-2" } })])).toBe(true);
  });
});

// Contract (plan: Parents is derived from the app's one list): a task is drawn in
// Parents when its parent is not among the tasks given, so no open task is hidden.
describe("topLevelOf", () => {
  const parent = task("A-1", { subTasks: [sub("A-2", "todo"), sub("A-3", "done")] });
  const childOf = (key: string, parentKey: string) => task(key, { parent: { id: parentKey, key: parentKey } });

  it("is empty for no tasks", () => {
    expect(topLevelOf([])).toEqual([]);
  });

  it("keeps every task, in order, when none has a parent", () => {
    const issues = [task("A-5"), task("A-1"), task("A-9", { parent: null })];
    expect(topLevelOf(issues).map((issue) => issue.key)).toEqual(["A-5", "A-1", "A-9"]);
  });

  it("keeps the parent and drops its sub-tasks, keeping the order of the rest", () => {
    const issues = [task("A-7"), childOf("A-2", "A-1"), parent, childOf("A-3", "A-1"), task("A-8")];
    const kept = topLevelOf(issues);
    expect(kept.map((issue) => issue.key)).toEqual(["A-7", "A-1", "A-8"]);
    expect(kept[1]).toBe(parent);
  });

  it("keeps a sub-task whose parent is not in the list", () => {
    const orphan = childOf("A-4", "A-99");
    expect(topLevelOf([task("A-7"), orphan])).toEqual([task("A-7"), orphan]);
  });

  it("looks the parent up by id, not by key", () => {
    const byKeyOnly = task("B-2", { parent: { id: "elsewhere", key: "A-1" } });
    expect(topLevelOf([parent, byKeyOnly]).map((issue) => issue.key)).toEqual(["A-1", "B-2"]);
  });
});

describe("rollUp", () => {
  it("is all zero for no sub-tasks", () => {
    expect(rollUp([])).toEqual({ total: 0, done: 0, blocked: 0, review: 0, live: 0 });
  });

  it("counts done, blocked, in review and running sub-tasks", () => {
    const running = { id: "r1", agentId: "a1", status: "running", waitReason: null } as SubTaskSummary["currentRun"];
    const queued = { id: "r2", agentId: "a1", status: "queued", waitReason: null } as SubTaskSummary["currentRun"];
    const roll = rollUp([
      sub("A-1", "done"),
      sub("A-2", "in_progress", { currentRun: running }),
      sub("A-3", "blocked"),
      sub("A-4", "blocked"),
      sub("A-5", "in_review"),
      sub("A-6", "todo", { currentRun: queued }),
    ]);
    expect(roll).toEqual({ total: 6, done: 1, blocked: 2, review: 1, live: 1 });
  });
});

describe("menuLine", () => {
  const titles: Record<string, string> = { in_progress: "In progress", done: "Done" };
  const title = (status: string) => titles[status] ?? status;

  it("reads key · status · assignee · title", () => {
    const line = menuLine(sub("REL-111", "in_progress", { assignee: { type: "agent", id: "a1", name: "Ada" } }), title);
    expect(line).toBe("REL-111 · In progress · Ada · Title REL-111");
  });

  it("says Unassigned when no one has it", () => {
    expect(menuLine(sub("REL-112", "done"), title)).toBe("REL-112 · Done · Unassigned · Title REL-112");
  });
});

describe("menuLead", () => {
  const titles: Record<string, string> = { in_progress: "In progress", done: "Done" };
  const title = (status: string) => titles[status] ?? status;

  it("reads key · status · assignee, without the title", () => {
    const lead = menuLead(sub("REL-111", "in_progress", { assignee: { type: "agent", id: "a1", name: "Ada" } }), title);
    expect(lead).toBe("REL-111 · In progress · Ada");
  });

  it("says Unassigned when no one has it", () => {
    expect(menuLead(sub("REL-112", "done"), title)).toBe("REL-112 · Done · Unassigned");
  });

  it("is the part of menuLine before the title", () => {
    const one = sub("REL-113", "done", { title: "An invented title" });
    expect(menuLine(one, title)).toBe(`${menuLead(one, title)} · An invented title`);
  });
});

describe("focusSubTaskAdd", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
  });

  it("focuses the panel's add field on the next frame", () => {
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      run(0);
      return 0;
    });
    document.body.innerHTML = `<button>other</button><input data-sub-task-add />`;
    focusSubTaskAdd();
    expect(document.activeElement).toBe(document.querySelector("[data-sub-task-add]"));
  });

  it("does nothing when the panel has no add field", () => {
    vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
      run(0);
      return 0;
    });
    expect(() => focusSubTaskAdd()).not.toThrow();
  });
});

// Contract (plan "A blocked parent says which sub-tasks it waits on"): the
// blocked sub-tasks, in the parent's order, for the card and the chip alike.
describe("blockedSubTasks", () => {
  it("keeps only the blocked sub-tasks, in order", () => {
    const subs = [sub("HUL-3", "blocked"), sub("HUL-1", "done"), sub("HUL-2", "blocked"), sub("HUL-4", "in_progress")];
    expect(blockedSubTasks({ subTasks: subs }).map((s) => s.key)).toEqual(["HUL-3", "HUL-2"]);
  });

  it("is empty without sub-tasks", () => {
    expect(blockedSubTasks({ subTasks: [] })).toEqual([]);
    expect(blockedSubTasks({})).toEqual([]);
  });
});

// Contract (plan "a fixed-width sub-task marker", D4): up to TICKS_MAX
// sub-tasks the bar has one part each; above it, one part per run of
// neighbouring sub-tasks with the same status, in their order.
describe("barParts", () => {
  const of = (statuses: string[]) => statuses.map((status, n) => sub(`S-${n}`, status));

  it("draws ticks up to 12", () => {
    expect(TICKS_MAX).toBe(12);
  });

  it("is empty without sub-tasks", () => {
    expect(barParts([])).toEqual([]);
  });

  it("gives one part per sub-task at 12, even when neighbours share a status", () => {
    const parts = barParts(of(Array(12).fill("todo")));
    expect(parts).toHaveLength(12);
    expect(parts.every((part) => part.status === "todo" && part.count === 1)).toBe(true);
  });

  it("gives one part per run at 13", () => {
    expect(barParts(of([...Array(12).fill("done"), "todo"]))).toEqual([
      { status: "done", count: 12 },
      { status: "todo", count: 1 },
    ]);
  });

  it("keeps the runs in order and does not merge them across it", () => {
    expect(barParts(of(["todo", "done", ...Array(3).fill("blocked"), ...Array(8).fill("todo"), "done"]))).toEqual([
      { status: "todo", count: 1 },
      { status: "done", count: 1 },
      { status: "blocked", count: 3 },
      { status: "todo", count: 8 },
      { status: "done", count: 1 },
    ]);
  });
});
