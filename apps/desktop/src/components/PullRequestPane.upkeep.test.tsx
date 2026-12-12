import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { PullRequest } from "../api";

// Contract (HUL-203, sub-task 2): the pane shows the upkeep buttons while the pull request is open, drafts
// included and before the detail loads; never on a merged or closed one, whatever the flags say. A press hands
// the returned row to the pane's own onChanged.

const { loadPullRequest, rerunFailedChecks, updatePullRequestBranch } = vi.hoisted(() => ({
  // Never settles: the buttons must not wait for the detail.
  loadPullRequest: vi.fn(() => new Promise(() => {})),
  rerunFailedChecks: vi.fn(),
  updatePullRequestBranch: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  loadPullRequest,
}));
vi.mock("../pullActionsApi", () => ({ rerunFailedChecks, updatePullRequestBranch }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import PullRequestPane from "./PullRequestPane";

afterEach(() => {
  cleanup();
  rerunFailedChecks.mockReset();
  updatePullRequestBranch.mockReset();
});

const pr = (over: Partial<PullRequest> = {}): PullRequest => ({
  id: "repo1#12",
  repoId: "repo1",
  repoName: "northwind/relay-api",
  number: 12,
  title: "Add retry with backoff to webhook delivery",
  url: "https://github.com/northwind/relay-api/pull/12",
  state: "open",
  draft: false,
  merged: false,
  authorLogin: "ada-bot",
  authorAvatarUrl: null,
  byAgent: true,
  headRef: "hul-7-retry",
  headSha: "abc",
  baseRef: "main",
  additions: 3,
  deletions: 1,
  changedFiles: 1,
  reviewState: "REVIEW_REQUESTED",
  changesRequested: 0,
  reviewRequestedFromMe: true,
  ciState: "FAILING",
  mergeable: "CLEAN",
  createdAt: new Date(Date.now() - 12 * 60_000).toISOString(),
  updatedAt: new Date(Date.now() - 12 * 60_000).toISOString(),
  mergedAt: null,
  issue: null,
  liveRun: null,
  behindBy: 2,
  canRerunChecks: true,
  canUpdateBranch: true,
  upkeepBlockedReason: null,
  ...over,
});

function setup(row: PullRequest) {
  const onChanged = vi.fn();
  const showToast = vi.fn();
  render(<PullRequestPane pr={row} onOpenTask={vi.fn()} onOpenSettings={vi.fn()} onChanged={onChanged} showToast={showToast} />);
  return { onChanged, showToast };
}

const rerun = () => screen.queryByRole("button", { name: "Re-run failed checks" });
const update = () => screen.queryByRole("button", { name: "Update from main" });

describe("PullRequestPane upkeep buttons", () => {
  it("shows both on an open pull request before its detail loads", () => {
    setup(pr());
    expect(rerun()).toBeTruthy();
    expect(update()).toBeTruthy();
  });

  it("shows them on a draft", () => {
    setup(pr({ draft: true }));
    expect(rerun()).toBeTruthy();
    expect(update()).toBeTruthy();
  });

  it("shows none on a merged pull request, even with the flags on", () => {
    setup(pr({ state: "closed", merged: true }));
    expect(rerun()).toBeNull();
    expect(update()).toBeNull();
  });

  it("shows none on a closed pull request, even with the flags on", () => {
    setup(pr({ state: "closed" }));
    expect(rerun()).toBeNull();
    expect(update()).toBeNull();
  });

  it("hands the returned row to the pane's onChanged after a re-run", async () => {
    const next = pr({ ciState: "RUNNING", canRerunChecks: false });
    rerunFailedChecks.mockResolvedValue(next);
    const { onChanged, showToast } = setup(pr());
    await userEvent.click(rerun()!);
    expect(rerunFailedChecks).toHaveBeenCalledTimes(1);
    expect(rerunFailedChecks).toHaveBeenCalledWith("repo1", 12);
    expect(showToast).toHaveBeenCalledWith("Checks are running again");
    expect(onChanged).toHaveBeenCalledWith(next);
  });

  it("hands the returned row to the pane's onChanged after an update", async () => {
    const next = pr({ headSha: "def", behindBy: 0, canUpdateBranch: false });
    updatePullRequestBranch.mockResolvedValue(next);
    const { onChanged, showToast } = setup(pr());
    await userEvent.click(update()!);
    expect(updatePullRequestBranch).toHaveBeenCalledTimes(1);
    expect(showToast).toHaveBeenCalledWith("Updated from main");
    expect(onChanged).toHaveBeenCalledWith(next);
  });
});
