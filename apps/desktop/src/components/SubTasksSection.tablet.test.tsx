/**
 * Sub-task rows on a tablet (iPad plan piece 3, T7): a drag started by a touch
 * is not dependable in the iOS web view, so at 820 a row is not draggable and
 * shows no grip or "Drag to reorder" title. The Mac keeps all three.
 */
import { render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue, SubTaskSummary } from "../api";
import type { Column } from "./TaskBoard";

vi.mock("../subTaskApi", () => ({
  createSubTask: vi.fn(),
  linkSubTask: vi.fn(),
  detachSubTask: vi.fn(),
  reorderSubTasks: vi.fn(),
  undoCreatedSubTask: vi.fn(),
}));

import { atTablet, leaveTablet } from "../test/tablet";
import SubTasksSection from "./SubTasksSection";

const columns: Column[] = [
  { status: "todo", title: "To do", owner: "human" },
  { status: "done", title: "Done", owner: "human" },
];

const sub = (id: string, key: string, title: string, status = "todo") =>
  ({ id, key, title, status, priority: "medium", assignee: null, currentRun: null }) as unknown as SubTaskSummary;

const parentIssue = {
  id: "p",
  key: "HUL-1",
  title: "The parent",
  projectId: "proj",
  status: "in_progress",
  priority: "high",
  parent: null,
  subTasks: [sub("s1", "HUL-2", "First step"), sub("s2", "HUL-3", "Second step", "done")],
} as unknown as Issue;

function setup() {
  render(
    <SubTasksSection
      issue={parentIssue}
      issues={[]}
      columns={columns}
      onOpen={vi.fn()}
      onChanged={vi.fn().mockResolvedValue(undefined)}
      onSaved={vi.fn()}
      onError={vi.fn()}
    />,
  );
}

const rows = () => Array.from(document.querySelectorAll<HTMLElement>(".mt-row[data-sub]"));

describe("sub-task rows on a tablet", () => {
  beforeEach(async () => {
    await atTablet();
  });
  afterEach(() => leaveTablet());

  it("are not draggable and show no grip or drag title", () => {
    setup();
    expect(rows()).toHaveLength(2);
    for (const row of rows()) {
      expect(row.getAttribute("draggable")).toBe("false");
      expect(row.getAttribute("title")).not.toBe("Drag to reorder");
      expect(row.querySelector(".sub-grip")).toBeNull();
    }
    expect(document.querySelector('[title="Drag to reorder"]')).toBeNull();
  });
});

describe("sub-task rows at the Mac width", () => {
  it("stay draggable, with the grip and the drag title", () => {
    setup();
    expect(rows()).toHaveLength(2);
    for (const row of rows()) {
      expect(row.getAttribute("draggable")).toBe("true");
      expect(row.getAttribute("title")).toBe("Drag to reorder");
      expect(row.querySelector(".sub-grip")).toBeTruthy();
    }
  });
});
