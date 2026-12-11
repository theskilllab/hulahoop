import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, Milestone } from "../api";
import type { Column } from "./TaskBoard";
import TaskList, { sortTasks, type TaskSort } from "./TaskList";

// Contract: the list shows ID, Title, Status, Priority, Assignee, Milestone; the
// Status, Priority and Milestone headers sort (a second click reverses), and
// the choice is kept in localStorage["hulahoop.tasks.sort"] as "<key>:<dir>".

const SORT_KEY = "hulahoop.tasks.sort";

const columns = [
  { status: "todo", title: "To do" },
  { status: "in_progress", title: "In progress" },
  { status: "done", title: "Done" },
] as unknown as Column[];

const milestones = [
  { id: "m-beta", projectId: null, title: "Beta", status: "open" },
  { id: "m-alpha", projectId: null, title: "alpha release", status: "open" },
] as unknown as Milestone[];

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
    labels: [],
    currentRun: null,
    ...over,
  }) as unknown as IssueSummary;

// Default order: status column order, then newest number first.
const issues = [
  task(1, { status: "done", priority: "low", milestoneId: "m-beta", assignee: { type: "agent", id: "a1", name: "Ada" } as never }),
  task(2, { status: "in_progress", priority: "urgent", dueDate: "2026-12-24" }),
  task(3, { status: "todo", priority: "high", milestoneId: "m-alpha" }),
  task(4, { status: "todo", priority: "med", milestoneId: "m-beta" }),
  task(5, { status: "in_progress", priority: "low", milestoneId: "m-gone" }),
];

function setup(list = issues) {
  return render(
    <TaskList issues={list} columns={columns} milestones={milestones} selectedId={null} onOpen={vi.fn()} onMenu={vi.fn()} />,
  );
}

const keys = () => within(screen.getByRole("list", { name: "Tasks" })).getAllByRole("listitem").map((row) => row.querySelector(".task-key")?.textContent);
const row = (key: string) => screen.getByText(key).closest(".task-row") as HTMLElement;
const head = () => document.querySelector(".task-list-head") as HTMLElement;

beforeEach(() => localStorage.clear());

describe("TaskList columns", () => {
  it("reads ID, Title, Status, Priority, Assignee, Milestone; no Due", () => {
    setup();
    const labels = Array.from(head().children).map((cell) => cell.textContent?.replace(/[↑↓]/g, "").trim());
    expect(labels).toEqual(["ID", "Title", "Status", "Priority", "Assignee", "Milestone"]);
    expect(head().textContent).not.toMatch(/Due/);
  });

  it("the header is not hidden from assistive technology", () => {
    setup();
    expect(head().getAttribute("aria-hidden")).toBeNull();
  });

  it("shows the milestone's title for a task in a milestone", () => {
    setup();
    expect(row("HUL-3").textContent).toContain("alpha release");
    expect(row("HUL-1").textContent).toContain("Beta");
  });

  it("leaves the milestone cell empty when the task has none, or one that does not resolve", () => {
    setup();
    for (const key of ["HUL-2", "HUL-5"]) {
      const cells = row(key).children;
      const last = cells[cells.length - 1] as HTMLElement;
      expect(last.textContent, key).toBe("");
      expect(row(key).textContent, key).not.toMatch(/—|--/);
    }
  });

  it("no longer shows the due date", () => {
    setup();
    expect(row("HUL-2").textContent).not.toMatch(/Dec|24/);
    expect(document.querySelector(".task-list .task-due")).toBeNull();
  });

  it("says Unassigned for a task without an assignee, and the name otherwise", () => {
    setup();
    const who = row("HUL-3").querySelector(".task-row-who") as HTMLElement;
    expect(who.textContent).toBe("Unassigned");
    expect(who.textContent).not.toContain("—");
    expect((row("HUL-1").querySelector(".task-row-who") as HTMLElement).textContent).toContain("Ada");
  });
});

describe("TaskList sorting", () => {
  it("defaults to today's order: status column order, then newest first", () => {
    setup();
    expect(keys()).toEqual(["HUL-4", "HUL-3", "HUL-5", "HUL-2", "HUL-1"]);
  });

  it("offers sort buttons for Status, Priority and Milestone only", () => {
    setup();
    for (const name of ["Sort by status", "Sort by priority", "Sort by milestone"]) {
      expect(screen.getByRole("button", { name })).toBeTruthy();
    }
    expect(screen.queryByRole("button", { name: /Sort by (id|title|assignee|due)/i })).toBeNull();
    const status = screen.getByRole("button", { name: "Sort by status" });
    expect(status.getAttribute("aria-pressed")).toBe("true");
    expect(status.getAttribute("title")).toBe("Sorted ascending");
    expect(screen.getByRole("button", { name: "Sort by priority" }).getAttribute("aria-pressed")).not.toBe("true");
  });

  it("sorts by priority, urgent first; a second click reverses", async () => {
    setup();
    const priority = screen.getByRole("button", { name: "Sort by priority" });
    await userEvent.click(priority);
    expect(priority.getAttribute("aria-pressed")).toBe("true");
    expect(priority.getAttribute("title")).toBe("Sorted ascending");
    // urgent, high, medium (med), low ×2 — the lows tie-break by status order (in_progress before done).
    expect(keys()).toEqual(["HUL-2", "HUL-3", "HUL-4", "HUL-5", "HUL-1"]);
    await userEvent.click(priority);
    expect(priority.getAttribute("title")).toBe("Sorted descending");
    expect(keys()).toEqual(["HUL-5", "HUL-1", "HUL-4", "HUL-3", "HUL-2"]);
  });

  it("sorts by milestone title, tasks without one last in both directions", async () => {
    setup();
    const milestone = screen.getByRole("button", { name: "Sort by milestone" });
    await userEvent.click(milestone);
    // alpha release, then Beta (HUL-4 todo before HUL-1 done), then the unresolved ones by status.
    expect(keys()).toEqual(["HUL-3", "HUL-4", "HUL-1", "HUL-5", "HUL-2"]);
    await userEvent.click(milestone);
    expect(keys()).toEqual(["HUL-4", "HUL-1", "HUL-3", "HUL-5", "HUL-2"]);
  });

  it("sorts by status descending on a second click of Status", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Sort by status" }));
    expect(keys()).toEqual(["HUL-1", "HUL-5", "HUL-2", "HUL-4", "HUL-3"]);
  });

  it("only the active header shows an arrow", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Sort by priority" }));
    expect(screen.getByRole("button", { name: "Sort by priority" }).textContent).toContain("↑");
    expect(screen.getByRole("button", { name: "Sort by status" }).textContent).not.toMatch(/[↑↓]/);
    expect(screen.getByRole("button", { name: "Sort by status" }).getAttribute("aria-pressed")).not.toBe("true");
  });

  it("keeps the choice across a remount", async () => {
    const view = setup();
    const milestone = screen.getByRole("button", { name: "Sort by milestone" });
    await userEvent.click(milestone);
    await userEvent.click(milestone);
    expect(localStorage.getItem(SORT_KEY)).toBe("milestone:desc");
    view.unmount();
    setup();
    expect(keys()).toEqual(["HUL-4", "HUL-1", "HUL-3", "HUL-5", "HUL-2"]);
    expect(screen.getByRole("button", { name: "Sort by milestone" }).getAttribute("title")).toBe("Sorted descending");
  });

  it("reads a saved sort and falls back to the default on an unreadable one", () => {
    localStorage.setItem(SORT_KEY, "priority:asc");
    const view = setup();
    expect(keys()).toEqual(["HUL-2", "HUL-3", "HUL-4", "HUL-5", "HUL-1"]);
    view.unmount();
    localStorage.setItem(SORT_KEY, "nonsense");
    setup();
    expect(keys()).toEqual(["HUL-4", "HUL-3", "HUL-5", "HUL-2", "HUL-1"]);
  });
});

describe("sortTasks", () => {
  const sorted = (sort: TaskSort, list = issues) => sortTasks(list, sort, columns, milestones).map((issue) => issue.key);

  it("returns a new array and leaves the input alone", () => {
    const input = [...issues];
    const out = sortTasks(input, { key: "status", dir: "asc" }, columns, milestones);
    expect(out).not.toBe(input);
    expect(input.map((issue) => issue.key)).toEqual(issues.map((issue) => issue.key));
  });

  it("status asc is the default order, unknown statuses last", () => {
    const odd = task(9, { status: "weird" as never });
    expect(sorted({ key: "status", dir: "asc" }, [...issues, odd])).toEqual(["HUL-4", "HUL-3", "HUL-5", "HUL-2", "HUL-1", "HUL-9"]);
  });

  it("an unknown priority ranks as medium", () => {
    const odd = task(9, { priority: "whatever" });
    expect(sorted({ key: "priority", dir: "asc" }, [task(1, { priority: "low" }), odd, task(2, { priority: "high" })])).toEqual([
      "HUL-2",
      "HUL-9",
      "HUL-1",
    ]);
  });

  it("a sub-task sorts and shows by its parent's priority", () => {
    const sub = task(9, { priority: "urgent", parent: { id: "p", key: "HUL-8", priority: "low" } });
    expect(sorted({ key: "priority", dir: "asc" }, [sub, task(2, { priority: "medium" })])).toEqual(["HUL-2", "HUL-9"]);
    setup([sub]);
    expect(row("HUL-9").querySelector(".task-row-prio")?.textContent).toBe("Low");
  });

  it("milestone titles compare without case (alpha before Beta)", () => {
    expect(sorted({ key: "milestone", dir: "asc" }, [task(1, { milestoneId: "m-beta" }), task(2, { milestoneId: "m-alpha" })])).toEqual([
      "HUL-2",
      "HUL-1",
    ]);
  });
});

// The Ready marker lives in the task panel only: a list row says nothing about it.
describe("TaskList planning marker", () => {
  it("shows no Ready or Unplanned on a Backlog row", () => {
    const backlog = [{ status: "backlog", title: "Backlog" }, ...columns] as unknown as Column[];
    render(
      <TaskList
        issues={[task(6, { status: "backlog", ready: true } as Partial<IssueSummary>)]}
        columns={backlog}
        milestones={milestones}
        selectedId={null}
        onOpen={vi.fn()}
        onMenu={vi.fn()}
      />,
    );
    expect(row("HUL-6").textContent).not.toMatch(/Ready|Unplanned/);
    expect(screen.queryByRole("group", { name: "Planning" })).toBeNull();
  });
});
