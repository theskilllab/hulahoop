import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "./api";
import { SUBS_KEY, focusSubTaskAdd, hasSubTasks, menuLine, readMode, rollUp } from "./subTasks";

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
