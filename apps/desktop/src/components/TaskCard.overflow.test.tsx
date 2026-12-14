/**
 * A board card with the meta row that overflowed its Backlog column: two
 * merge-order keys, a pull request number and a parent with twelve sub-tasks,
 * three of them blocked. Each part that may be cut carries the class the
 * shrink rules target and keeps its full wording in its title; the rules
 * themselves are checked as stylesheet text in `phoneLayout.test.ts`.
 */
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import TaskCard from "./TaskCard";

const sub = (n: number, status: string) => ({
  id: `s${n}`,
  key: `HUL-${100 + n}`,
  title: `Sub-task ${n}`,
  status,
  priority: "medium",
  assignee: null,
  currentRun: null,
});

const wide = {
  id: "i1",
  key: "HUL-240",
  title: "A parent waiting on two merges, with a pull request and twelve sub-tasks",
  status: "backlog",
  priority: "high",
  projectId: "p1",
  labels: [],
  dueDate: null,
  assignee: { type: "agent", id: "a1", name: "Developer" },
  currentRun: null,
  prNumber: 1234,
  mergeAfter: ["HUL-238", "HUL-239"],
  mergeBefore: [],
  subTasks: [
    ...[1, 2, 3].map((n) => sub(n, "blocked")),
    ...[4, 5, 6, 7, 8, 9, 10, 11, 12].map((n) => sub(n, n < 7 ? "done" : "todo")),
  ],
} as unknown as IssueSummary;

function renderCard() {
  const { container } = render(
    <TaskCard
      issue={wide}
      selected={false}
      dragging={false}
      onOpen={vi.fn()}
      onMenu={vi.fn()}
      onDragStart={vi.fn()}
      onDragEnd={vi.fn()}
      onSubTasks={vi.fn()}
    />,
  );
  const meta = container.querySelector(".task-meta") as HTMLElement;
  return { meta };
}

describe("a card whose meta row is wider than its column", () => {
  it("draws the merge order as `.task-order`, with both keys in its title", () => {
    const { meta } = renderCard();
    const order = meta.querySelector(".task-order") as HTMLElement;
    expect(order.textContent).toContain("after HUL-238, HUL-239");
    expect(order.title).toBe("Merge HUL-238, HUL-239 first");
  });

  it("draws the pull request as `.task-pr`, with its number in its title", () => {
    const { meta } = renderCard();
    const pr = meta.querySelector(".task-pr") as HTMLElement;
    expect(pr.textContent).toContain("PR #1234");
    expect(pr.title).toContain("#1234");
  });

  it("draws the blocked chip as `.sub-blocked`, with every blocked key in its title", () => {
    const { meta } = renderCard();
    const chip = meta.querySelector(".sub-blocked") as HTMLElement;
    expect(chip.title).toBe("Blocked sub-tasks: HUL-101, HUL-102, HUL-103");
  });

  it("draws the marker as `.submark` with one tick per sub-task in `.sm-bar`, and the count in its title", () => {
    const { meta } = renderCard();
    const marker = meta.querySelector(".submark") as HTMLElement;
    expect(marker.title).toBe("3 of 12 sub-tasks done");
    expect(marker.querySelectorAll(".sm-bar i")).toHaveLength(12);
  });

  it("keeps the key, priority and assignee in the row, as they never give way", () => {
    const { meta } = renderCard();
    expect(meta.querySelector(".task-key")?.textContent).toBe("HUL-240");
    expect(screen.getByRole("img", { name: /^Priority: / })).toBeTruthy();
    expect(meta.querySelector('[title="Assigned to Developer"]')).toBeTruthy();
  });
});
