/**
 * A board card on a tablet (iPad plan piece 3, T7): a drag started by a touch
 * is not dependable in the iOS web view, so at 820 the card is not draggable;
 * the move is made from the task's Status field. The Mac keeps the drag.
 */
import { render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";

import { atTablet, leaveTablet } from "../test/tablet";
import TaskCard from "./TaskCard";

const issue = {
  id: "i1",
  key: "HUL-240",
  title: "A card on the board",
  status: "todo",
  priority: "medium",
  projectId: "p1",
  labels: [],
  dueDate: null,
  assignee: null,
  currentRun: null,
  prNumber: null,
  mergeAfter: [],
  mergeBefore: [],
  subTasks: [],
} as unknown as IssueSummary;

function card() {
  const { container } = render(
    <TaskCard
      issue={issue}
      selected={false}
      dragging={false}
      onOpen={vi.fn()}
      onMenu={vi.fn()}
      onDragStart={vi.fn()}
      onDragEnd={vi.fn()}
    />,
  );
  return container.querySelector<HTMLElement>(".task-card")!;
}

describe("a board card on a tablet", () => {
  beforeEach(async () => {
    await atTablet();
  });
  afterEach(() => leaveTablet());

  it("is not draggable", () => {
    expect(card().getAttribute("draggable")).toBe("false");
  });
});

describe("a board card at the Mac width", () => {
  it("is draggable", () => {
    expect(card().getAttribute("draggable")).toBe("true");
  });
});
