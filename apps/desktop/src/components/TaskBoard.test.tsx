import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IssueStatus, IssueSummary, SubTaskSummary } from "../api";
import TaskBoard, { FALLBACK_COLUMNS } from "./TaskBoard";
import { TASK_DRAG_TYPE } from "./TaskCard";

// Contract (plan "A parent's status follows its sub-tasks", Done when 5): a
// parent's card may be dropped on any column but its own. The drop goes to the
// server, which moves its sub-tasks or refuses; a task without sub-tasks still
// drops only where its `moves` allow.

afterEach(cleanup);

const sub = (key: string, status: string): SubTaskSummary =>
  ({ id: `id-${key}`, key, title: `Title ${key}`, status, assignee: null, currentRun: null }) as SubTaskSummary;

const task = (id: string, status: IssueStatus, moves: IssueStatus[], subTasks: SubTaskSummary[] = []): IssueSummary =>
  ({ id, key: id, title: `Task ${id}`, status, priority: "medium", moves, subTasks }) as unknown as IssueSummary;

function board(issues: IssueSummary[]) {
  const onMove = vi.fn();
  render(
    <TaskBoard
      issues={issues}
      columns={FALLBACK_COLUMNS}
      selectedId={null}
      hiddenDone={0}
      onOpen={() => {}}
      onMenu={() => {}}
      onMove={onMove}
      onShowDone={() => {}}
    />,
  );
  return onMove;
}

const column = (title: string) => screen.getByRole("listitem", { name: new RegExp(`^${title}, `) });

function drop(id: string, title: string) {
  fireEvent.drop(column(title), { dataTransfer: { types: [TASK_DRAG_TYPE], getData: () => id } });
}

function dragStart(id: string) {
  const card = screen.getByText(`Task ${id}`).closest("button")!;
  fireEvent.dragStart(card, { dataTransfer: { setData: () => {}, effectAllowed: "" } });
}

describe("a parent's card on the board", () => {
  const parent = task("HUL-44", "todo", ["todo"], [sub("HUL-45", "todo"), sub("HUL-46", "backlog")]);

  it("drops on a column outside its moves and asks the server", () => {
    const onMove = board([parent]);
    drop("HUL-44", "In progress");
    expect(onMove).toHaveBeenCalledWith(parent, "in_progress");
    drop("HUL-44", "Done");
    expect(onMove).toHaveBeenCalledWith(parent, "done");
  });

  it("does not drop on its own column", () => {
    const onMove = board([parent]);
    drop("HUL-44", "To do");
    expect(onMove).not.toHaveBeenCalled();
  });

  it("closes no column but its own while dragged", () => {
    board([parent]);
    dragStart("HUL-44");
    for (const title of ["Backlog", "In progress", "Blocked", "In review", "Done"]) {
      expect(column(title).classList.contains("closed")).toBe(false);
    }
  });
});

describe("a task without sub-tasks on the board", () => {
  const plain = task("HUL-50", "todo", ["in_progress"]);

  it("still drops only where its moves allow", () => {
    const onMove = board([plain]);
    drop("HUL-50", "Done");
    expect(onMove).not.toHaveBeenCalled();
    drop("HUL-50", "In progress");
    expect(onMove).toHaveBeenCalledWith(plain, "in_progress");
  });

  it("closes the columns it cannot go to while dragged", () => {
    board([plain]);
    dragStart("HUL-50");
    expect(column("Done").classList.contains("closed")).toBe(true);
  });
});
