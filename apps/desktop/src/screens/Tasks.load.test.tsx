import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";
import type { TaskLoad } from "../taskLoad";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
}));

import Tasks from "./Tasks";

// Contract (task "Done when" 5, plan T5): the board area is never simply empty.
// Before the list has landed it says it is loading; a failed first load says so
// with a retry; a landed, empty list says there are no tasks.

const task = (id: string, key: string): IssueSummary =>
  ({
    id,
    key,
    title: `Title ${key}`,
    status: "todo",
    priority: "medium",
    projectId: null,
    milestoneId: null,
    labels: [],
    assignee: null,
    currentRun: null,
    moves: [],
    parent: null,
    subTasks: [],
  }) as unknown as IssueSummary;

function setup(issues: IssueSummary[], layout: "board" | "list", load?: TaskLoad, onRetry?: () => Promise<void>) {
  localStorage.setItem("hulahoop.tasks.layout", layout);
  const extra = { load, onRetry } as Record<string, unknown>;
  render(
    <Tasks
      workspaceId="w1"
      issues={issues}
      projects={[]}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onNewArtifact={() => {}}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={null}
      onOpen={() => {}}
      onNew={() => {}}
      onChanged={() => {}}
      {...extra}
    />,
  );
}

const drawnIds = () => [...document.querySelectorAll<HTMLElement>("[data-issue-id]")].map((el) => el.dataset.issueId);

beforeEach(() => localStorage.clear());

describe("the board area while the list loads", () => {
  for (const layout of ["board", "list"] as const) {
    it(`says it is loading and draws no card, in the ${layout}`, () => {
      setup([], layout, { state: "loading" });
      expect(screen.getByRole("status").textContent).toContain("Loading tasks…");
      expect(drawnIds()).toEqual([]);
      expect(screen.queryByText("No tasks here")).toBeNull();
      expect(screen.queryByText(/^0 open/)).toBeNull();
    });
  }
});

describe("the board area after a failed first load", () => {
  it("shows the error and a retry that waits for its answer", async () => {
    let settle: () => void = () => {};
    const onRetry = vi.fn(() => new Promise<void>((resolve) => (settle = resolve)));
    setup([], "board", { state: "failed", message: "connection refused" }, onRetry);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Could not load tasks");
    expect(alert.textContent).toContain("connection refused");
    expect(drawnIds()).toEqual([]);

    const retry = screen.getByRole("button", { name: "Try again" }) as HTMLButtonElement;
    await userEvent.click(retry);
    expect(onRetry).toHaveBeenCalledTimes(1);
    expect(retry.disabled).toBe(true);
    await act(async () => settle());
    expect(retry.disabled).toBe(false);
  });
});

describe("the board area once the list has landed", () => {
  it("says there are no tasks when the list is empty", () => {
    setup([], "list", { state: "ready" });
    expect(screen.getByText("No tasks here")).toBeTruthy();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("draws the tasks, as it does when no load state is given", () => {
    setup([task("id-1", "HUL-1"), task("id-2", "HUL-2")], "board", { state: "ready" });
    expect(drawnIds()).toEqual(["id-1", "id-2"]);
    expect(screen.getByText(/^2 open/)).toBeTruthy();
  });
});
