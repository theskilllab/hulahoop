/**
 * The back swipe on a tablet at 820 (iPad plan D13): it goes back only where
 * a back control shows, a run's transcript inside a task, and the task stays
 * open. Beside a list, a task by the board, an Inbox item or a pull request,
 * it changes nothing and no Back button is on screen.
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue, IssueSummary, PullRequest, PullRequestDetail, Run, WorkflowDoc } from "./api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  loadIssueDetail: vi.fn(),
  loadTranscript: vi.fn(),
  loadPullRequests: vi.fn(),
  loadPullRequestSyncStatus: vi.fn(),
  loadGithubAccount: vi.fn(),
  loadConnections: vi.fn(),
  loadPullRequest: vi.fn(),
  syncPullRequests: vi.fn(),
  loadRunnerCapacity: vi.fn(),
}));
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));
vi.mock("./lumiApi", () => ({ undoLumiAction: vi.fn() }));
vi.mock("./ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import Inbox from "./screens/Inbox";
import PullRequests from "./screens/PullRequests";
import Tasks from "./screens/Tasks";
import { installSwipeBack } from "./swipeBack";
import { atTablet, leaveTablet } from "./test/tablet";

/** A one-finger swipe from the left edge to the middle of an iPad in portrait. */
function edgeSwipe(target: Element) {
  fireEvent.touchStart(target, { touches: [{ clientX: 6, clientY: 400 }] });
  fireEvent.touchEnd(target, { changedTouches: [{ clientX: 300, clientY: 410 }] });
}

// A word match: a fixture's title says "backoff".
const noBack = () => expect(screen.queryByRole("button", { name: /\bback\b/i })).toBeNull();

const run = {
  id: "r1",
  agentId: "a1",
  status: "succeeded",
  attempt: 1,
  adapter: "pi",
  flags: [],
  tokensIn: 0,
  tokensOut: 0,
  startedAt: "2026-01-01T00:00:00Z",
  finishedAt: "2026-01-01T00:01:00Z",
  model: "m1",
} as unknown as Run;

const summary = {
  id: "i1",
  key: "HUL-1",
  title: "A task",
  status: "todo",
  priority: "medium",
  projectId: null,
  labels: [],
  parent: null,
  subTasks: [],
} as unknown as IssueSummary;

const detail = (runs: Run[] = []) =>
  ({
    ...summary,
    number: 1,
    projectPrefix: "HUL",
    milestoneId: null,
    body: "What the task asks.",
    dueDate: null,
    assignee: null,
    attempt: 0,
    runCount: runs.length,
    mergeRevision: null,
    prUrl: null,
    prNumber: null,
    pinnedCommentId: null,
    blockedBy: null,
    projectName: null,
    moves: [],
    files: [],
    runs,
    reviews: [],
    comments: [],
    currentRun: null,
  }) as unknown as Issue;

function tasks(openId: string | null) {
  const onOpen = vi.fn();
  render(
    <Tasks
      workspaceId="w1"
      issues={[summary]}
      projects={[]}
      agents={[{ id: "a1", name: "Builder" }] as never[]}
      milestones={[]}
      artifacts={[]}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={openId}
      onOpen={onOpen}
      onNew={() => {}}
      onChanged={() => {}}
    />,
  );
  return onOpen;
}

const panel = () => document.querySelector(".side-panel") as HTMLElement;

const blocked = {
  ...summary,
  status: "blocked",
  number: 1,
  milestoneId: null,
  dueDate: null,
  assignee: null,
  currentRun: null,
  blockedBy: "Postgres or SQLite?",
  pinnedCommentId: "c1",
  pinnedComment: { id: "c1", author: "Architect", authorType: "agent", body: "Postgres or SQLite?", pinned: true, createdAt: new Date().toISOString() },
  prNumber: null,
  prUrl: null,
  updatedAt: new Date().toISOString(),
  moves: [],
} as unknown as IssueSummary;

const pullRequest = {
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
  ciState: "PASSING",
  mergeable: "CLEAN",
  behindBy: null,
  canRerunChecks: false,
  canUpdateBranch: false,
  upkeepBlockedReason: null,
  createdAt: new Date().toISOString(),
  updatedAt: new Date().toISOString(),
  mergedAt: null,
  issue: null,
  liveRun: null,
} as unknown as PullRequest;

const prDetail = {
  pullRequest,
  body: null,
  files: [{ path: "src/deliver.ts", previousPath: null, status: "modified", additions: 1, deletions: 1, patch: "@@ -1,2 +1,2 @@\n keep\n-old\n+new" }],
  comments: [],
  reviews: [],
  checks: [],
  mergeMethods: ["SQUASH"],
  lastMergeMethod: "SQUASH",
  canReview: true,
  reviewBlockedReason: null,
  canApprove: true,
  approveBlockedReason: null,
  canMerge: true,
  mergeBlockedReason: null,
  canDeleteBranch: false,
} as unknown as PullRequestDetail;

let stop: () => void = () => {};
beforeEach(async () => {
  localStorage.clear();
  await atTablet();
  api.gql.mockResolvedValue({});
  api.loadIssueDetail.mockResolvedValue(detail());
  api.loadTranscript.mockReturnValue(new Promise(() => {}));
  api.loadPullRequests.mockResolvedValue([pullRequest]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadGithubAccount.mockResolvedValue(null);
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
  api.loadPullRequest.mockResolvedValue(prDetail);
  api.loadRunnerCapacity.mockResolvedValue(null);
  stop = installSwipeBack();
});
afterEach(() => {
  stop();
  leaveTablet();
});

describe("on a tablet a swipe from the left edge", () => {
  it("leaves a run's transcript for its task, and the task stays open", async () => {
    api.loadIssueDetail.mockResolvedValue(detail([run]));
    const onOpen = tasks("i1");
    await userEvent.click(await screen.findByRole("button", { name: "Open transcript" }));
    expect(screen.getByRole("button", { name: "← Back to HUL-1" })).toBeTruthy();

    edgeSwipe(panel());
    expect(screen.queryByRole("button", { name: "← Back to HUL-1" })).toBeNull();
    expect(panel()?.className).toBe("side-panel docked");
    expect(onOpen).not.toHaveBeenCalled();

    edgeSwipe(panel());
    expect(onOpen).not.toHaveBeenCalled();
    expect(panel()).toBeTruthy();
  });

  it("changes nothing with a task beside the board", async () => {
    const onOpen = tasks("i1");
    await screen.findByRole("textbox", { name: "Title" });
    expect(panel().className).toBe("side-panel docked");
    noBack();
    edgeSwipe(panel());
    expect(onOpen).not.toHaveBeenCalled();
    expect(panel().className).toBe("side-panel docked");
    expect(screen.getByRole("list", { name: "Board" })).toBeTruthy();
  });

  it("changes nothing with an Inbox item beside the list", async () => {
    const workflow = { source: "", updatedAt: null, errors: [], sections: [] } as unknown as WorkflowDoc;
    render(
      <Inbox
        issues={[blocked]}
        proposals={[]}
        projects={[]}
        workflow={workflow}
        onOpenTask={vi.fn()}
        onOpenSettings={vi.fn()}
        onChanged={vi.fn()}
        onProposalsChanged={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    const item = await screen.findByText("Postgres or SQLite?", { selector: ".split-pane-detail *" });
    expect(screen.getByRole("button", { name: "Close Inbox detail" })).toBeTruthy();
    noBack();
    edgeSwipe(item);
    expect(document.querySelector(".split-pane-detail")?.textContent).toContain("Postgres or SQLite?");
    expect(document.querySelector(".split-pane.nodetail")).toBeNull();
    noBack();
  });

  it("changes nothing with a pull request beside the list", async () => {
    const { container } = render(<PullRequests onOpenTask={vi.fn()} onChanged={vi.fn()} />);
    await screen.findByText("src/deliver.ts");
    await userEvent.click(screen.getByRole("button", { name: /Add retry with backoff/ }));
    const split = container.querySelector(".prsplit") as HTMLElement;
    const before = split.className;
    noBack();
    edgeSwipe(screen.getByText("src/deliver.ts"));
    await waitFor(() => expect(screen.getByText("src/deliver.ts")).toBeTruthy());
    expect(split.className).toBe(before);
    expect(split.classList.contains("nodetail")).toBe(false);
    expect(container.querySelector(".prdetail")?.textContent).toContain("src/deliver.ts");
    expect(screen.getByRole("button", { name: "Close Pull requests detail" })).toBeTruthy();
    noBack();
  });
});
