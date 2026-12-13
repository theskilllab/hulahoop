/**
 * A task's detail at a phone's width: the panel opens full screen with Back in
 * place of maximize, dock and close, and shows every section the Mac shows.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { loadIssueDetail, type Issue, type IssueSummary } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
  loadIssueDetail: vi.fn(),
}));

import { atPhoneWidth, resetWidth } from "../test/device";
import Tasks from "./Tasks";

const summary = {
  id: "i1",
  key: "HUL-1",
  title: "A task",
  status: "todo",
  priority: "medium",
  projectId: "p1",
  labels: [],
  subTasks: [],
} as unknown as IssueSummary;

const detail = {
  id: "i1",
  key: "HUL-1",
  number: 1,
  projectId: "p1",
  projectPrefix: "HUL",
  milestoneId: null,
  title: "A task",
  body: "What the task asks.",
  status: "todo",
  priority: "medium",
  dueDate: null,
  assignee: null,
  attempt: 0,
  runCount: 0,
  mergeRevision: null,
  prUrl: null,
  prNumber: null,
  pinnedCommentId: null,
  blockedBy: null,
  projectName: "Hulahoop",
  moves: ["in_progress"],
  files: [],
  runs: [],
  reviews: [],
  comments: [],
  currentRun: null,
  parent: null,
  subTasks: [{ id: "i2", key: "HUL-2", title: "A sub-task", status: "todo", priority: "medium", assignee: null, currentRun: null }],
} as unknown as Issue;

const projects = [{ id: "p1", name: "Hulahoop", prefix: "HUL" }] as never[];

function setup() {
  localStorage.setItem("hulahoop.tasks.layout", "list");
  const onOpen = vi.fn();
  render(
    <Tasks
      workspaceId="w1"
      issues={[summary]}
      projects={projects}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId="i1"
      onOpen={onOpen}
      onNew={() => {}}
      onChanged={() => {}}
    />,
  );
  return onOpen;
}

beforeEach(() => {
  localStorage.clear();
  atPhoneWidth();
  vi.mocked(loadIssueDetail).mockResolvedValue(detail);
});
afterEach(() => resetWidth());

describe("a task's panel on a phone", () => {
  it("has a Back button and no Maximize, Dock or Close", async () => {
    setup();
    await screen.findByRole("textbox", { name: "Title" });
    const panel = screen.getByRole("dialog", { name: "Task HUL-1" });
    expect(screen.getByRole("button", { name: "Back" }).closest(".side-panel")).toBe(panel);
    expect(screen.queryByRole("button", { name: "Maximize panel" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Dock the panel|Float the panel/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Close (Esc)" })).toBeNull();
  });

  it("shows the title, the properties, the description, the sub-tasks and the activity", async () => {
    setup();
    expect(await screen.findByRole("textbox", { name: "Title" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Task properties" })).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Description" })).toBeTruthy();
    expect(screen.getByRole("region", { name: /^Sub-tasks/ })).toBeTruthy();
    expect(screen.getByRole("region", { name: /^Activity/ })).toBeTruthy();
    expect(screen.getByText("A sub-task")).toBeTruthy();
  });

  it("closes the task from Back", async () => {
    const onOpen = setup();
    await screen.findByRole("textbox", { name: "Title" });
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(onOpen).toHaveBeenCalledWith(null);
  });
});
