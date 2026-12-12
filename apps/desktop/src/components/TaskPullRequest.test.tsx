import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IssuePullRequest, PullRequest } from "../api";

// Contract (HUL-203, sub-task 2): the task's "Pull request" row shows the CI chip (not when merged) and the
// two upkeep buttons; a successful press hands its toast sentence to onDone, which reloads the task.

const { rerunFailedChecks, updatePullRequestBranch } = vi.hoisted(() => ({
  rerunFailedChecks: vi.fn(),
  updatePullRequestBranch: vi.fn(),
}));
vi.mock("../pullActionsApi", () => ({ rerunFailedChecks, updatePullRequestBranch }));

import TaskPullRequest from "./TaskPullRequest";

afterEach(() => {
  cleanup();
  rerunFailedChecks.mockReset();
  updatePullRequestBranch.mockReset();
});

const row = (over: Partial<IssuePullRequest> = {}): IssuePullRequest => ({
  id: "repo1#12",
  repoId: "repo1",
  repoName: "northwind/relay-api",
  number: 12,
  url: "https://github.com/northwind/relay-api/pull/12",
  state: "open",
  merged: false,
  headSha: "abc",
  baseRef: "main",
  ciState: "FAILING",
  mergeable: "CLEAN",
  behindBy: 0,
  canRerunChecks: true,
  canUpdateBranch: false,
  upkeepBlockedReason: null,
  ...over,
});

describe("TaskPullRequest", () => {
  it("renders nothing for a null pull request", () => {
    const { container } = render(<TaskPullRequest pullRequest={null} onDone={vi.fn()} />);
    expect(container.innerHTML).toBe("");
  });

  it("renders nothing for a missing pull request", () => {
    const { container } = render(<TaskPullRequest pullRequest={undefined} onDone={vi.fn()} />);
    expect(container.innerHTML).toBe("");
  });

  it("shows CI failing and Re-run on an open failing pull request", () => {
    render(<TaskPullRequest pullRequest={row()} onDone={vi.fn()} />);
    expect(screen.getByText("CI failing")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Re-run failed checks" })).toBeTruthy();
  });

  it("shows Update from the base when the branch is behind", () => {
    render(<TaskPullRequest pullRequest={row({ ciState: "PASSING", canRerunChecks: false, canUpdateBranch: true, behindBy: 3 })} onDone={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Update from main" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Re-run failed checks" })).toBeNull();
  });

  it("shows no CI chip and no button on a merged pull request", () => {
    const { container } = render(
      <TaskPullRequest
        pullRequest={row({ state: "closed", merged: true, ciState: "PASSING", canRerunChecks: false, canUpdateBranch: false })}
        onDone={vi.fn()}
      />,
    );
    expect(screen.queryByText(/CI /)).toBeNull();
    expect(container.querySelector("button")).toBeNull();
  });

  it("hands the toast sentence to onDone after a successful re-run", async () => {
    rerunFailedChecks.mockResolvedValue({ ...row(), ciState: "RUNNING" } as unknown as PullRequest);
    const onDone = vi.fn();
    render(<TaskPullRequest pullRequest={row()} onDone={onDone} />);
    await userEvent.click(screen.getByRole("button", { name: "Re-run failed checks" }));
    expect(rerunFailedChecks).toHaveBeenCalledTimes(1);
    expect(rerunFailedChecks).toHaveBeenCalledWith("repo1", 12);
    expect(onDone).toHaveBeenCalledTimes(1);
    expect(onDone).toHaveBeenCalledWith("Checks are running again");
  });

  it("shows a refusal and does not call onDone", async () => {
    rerunFailedChecks.mockRejectedValue(new Error("CI is still running on #12"));
    const onDone = vi.fn();
    render(<TaskPullRequest pullRequest={row()} onDone={onDone} />);
    await userEvent.click(screen.getByRole("button", { name: "Re-run failed checks" }));
    expect(screen.getByRole("alert").textContent).toBe("CI is still running on #12");
    expect(onDone).not.toHaveBeenCalled();
  });
});
