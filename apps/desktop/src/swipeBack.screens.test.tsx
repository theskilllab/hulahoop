/**
 * The back swipe on the screens at a phone's width: from the left edge it does
 * what the screen's back control does, on a task's detail, its transcript,
 * Lumi, an Inbox item's pushed detail and a pull request's detail. On a tab
 * screen, away from the edge, or while a sheet is open it does nothing, and no
 * touch is ever default-prevented, so the board's own sideways scroll is left
 * to the web view.
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue, IssueSummary, PullRequest, PullRequestDetail, Run } from "./api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  loadIssueDetail: vi.fn(),
  loadTranscript: vi.fn(),
  askLumi: vi.fn(),
  loadLumiMessages: vi.fn(),
  loadPullRequests: vi.fn(),
  loadPullRequestSyncStatus: vi.fn(),
  loadGithubAccount: vi.fn(),
  loadConnections: vi.fn(),
  loadPullRequest: vi.fn(),
  syncPullRequests: vi.fn(),
}));
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));
vi.mock("./lumiApi", () => ({ undoLumiAction: vi.fn() }));
vi.mock("./ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import SplitPane from "./components/SplitPane";
import Lumi from "./screens/Lumi";
import PullRequests from "./screens/PullRequests";
import Tasks from "./screens/Tasks";
import { installSwipeBack } from "./swipeBack";
import { atPhoneWidth, resetWidth } from "./test/device";

type Point = { x: number; y: number };
const EDGE_START: Point = { x: 6, y: 400 };
const EDGE_END: Point = { x: 180, y: 410 };
const MID_START: Point = { x: 300, y: 400 };
const MID_END: Point = { x: 40, y: 405 };

/** A one-finger touch; true when neither event was default-prevented. */
function swipe(target: Element, from: Point, to: Point): boolean {
  const started = fireEvent.touchStart(target, { touches: [{ clientX: from.x, clientY: from.y }] });
  const ended = fireEvent.touchEnd(target, { changedTouches: [{ clientX: to.x, clientY: to.y }] });
  return started && ended;
}
const edgeSwipe = (target: Element) => swipe(target, EDGE_START, EDGE_END);

const run: Run = {
  id: "r1",
  agentId: "a1",
  status: "succeeded",
  attempt: 1,
  adapter: "pi",
  flags: [],
  headBookmark: null,
  headRevision: null,
  diffSha: null,
  commitName: null,
  commitEmail: null,
  prUrl: null,
  prNumber: null,
  blockedBy: null,
  projectName: null,
  error: null,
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
    id: "i1",
    key: "HUL-1",
    number: 1,
    projectId: null,
    projectPrefix: "HUL",
    milestoneId: null,
    title: "A task",
    body: "What the task asks.",
    status: "todo",
    priority: "medium",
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
    parent: null,
    subTasks: [],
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
const board = () => screen.getByRole("list", { name: "Board" });

let stop: () => void = () => {};
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});
beforeEach(() => {
  localStorage.clear();
  atPhoneWidth();
  api.gql.mockResolvedValue({});
  api.loadIssueDetail.mockResolvedValue(detail());
  api.loadTranscript.mockReturnValue(new Promise(() => {}));
  api.loadLumiMessages.mockResolvedValue([]);
  stop = installSwipeBack();
});
afterEach(() => {
  stop();
  resetWidth();
});

describe("a swipe from the left edge goes back", () => {
  it("closes a task's detail, as Back does", async () => {
    const onOpen = tasks("i1");
    await screen.findByRole("textbox", { name: "Title" });
    expect(edgeSwipe(panel())).toBe(true);
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(onOpen).toHaveBeenCalledWith(null);
  });

  it("leaves a transcript for its task first, and closes the task on the next swipe", async () => {
    api.loadIssueDetail.mockResolvedValue(detail([run]));
    const onOpen = tasks("i1");
    await userEvent.click(await screen.findByRole("button", { name: "Open transcript" }));
    expect(screen.getByRole("button", { name: "← Back to HUL-1" })).toBeTruthy();

    edgeSwipe(panel());
    expect(screen.queryByRole("button", { name: "← Back to HUL-1" })).toBeNull();
    expect(onOpen).not.toHaveBeenCalled();

    edgeSwipe(panel());
    expect(onOpen).toHaveBeenCalledWith(null);
  });

  it("closes Lumi, as its Back does", async () => {
    const onToggle = vi.fn();
    render(
      <Lumi
        workspace={{ id: "w", name: "W", slug: "w", defaultPrefix: "HUL", lumiHarness: "pi", lumiModel: "m1", timeZone: null } as never}
        context="the board"
        open
        onToggle={onToggle}
        onActed={() => {}}
        onOpenSettings={() => {}}
        onOpenIssue={() => {}}
        onOpenArtifact={() => {}}
        onOpenRoutine={() => {}}
        back="Tasks"
      />,
    );
    const chat = await screen.findByRole("complementary", { name: "Lumi" });
    expect(edgeSwipe(chat)).toBe(true);
    expect(onToggle).toHaveBeenCalledTimes(1);
    expect(onToggle).toHaveBeenCalledWith(false);
  });

  it("returns from an Inbox item's pushed detail to the list", () => {
    const onBack = vi.fn();
    render(<SplitPane label="Inbox" list={<p>The list</p>} detail={<p>The item</p>} pushed={{ open: true, onBack, back: "Inbox" }} />);
    edgeSwipe(screen.getByText("The item"));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("returns from a pull request's detail to the list", async () => {
    api.loadPullRequests.mockResolvedValue([pullRequest]);
    api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
    api.loadGithubAccount.mockResolvedValue(null);
    api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
    api.loadPullRequest.mockResolvedValue(prDetail);
    const { container } = render(<PullRequests onOpenTask={vi.fn()} onChanged={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: /Add retry with backoff/ }));
    await screen.findByText("src/deliver.ts");
    const split = container.querySelector(".prsplit") as HTMLElement;
    expect(split.classList.contains("showdetail")).toBe(true);
    edgeSwipe(screen.getByText("src/deliver.ts"));
    await waitFor(() => expect(split.classList.contains("showdetail")).toBe(false));
  });
});

describe("the swipe does nothing", () => {
  it("on a tab screen: Tasks with no task open", () => {
    const onOpen = tasks(null);
    expect(edgeSwipe(board())).toBe(true);
    expect(onOpen).not.toHaveBeenCalled();
    expect(board()).toBeTruthy();
  });

  it("for a sideways swipe on the board that starts away from the edge, and the touch is not taken", () => {
    const onOpen = tasks(null);
    const column = board().querySelector(".task-col-body") ?? board();
    expect(swipe(column, MID_START, MID_END)).toBe(true);
    expect(swipe(column, { x: 100, y: 400 }, { x: 300, y: 400 })).toBe(true);
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("for a sideways swipe on an open task's detail that starts away from the edge", async () => {
    const onOpen = tasks("i1");
    await screen.findByRole("textbox", { name: "Title" });
    expect(swipe(panel(), { x: 100, y: 400 }, { x: 300, y: 400 })).toBe(true);
    expect(swipe(panel(), MID_START, MID_END)).toBe(true);
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("while a sheet is open over a task's detail", async () => {
    const onOpen = tasks("i1");
    await screen.findByRole("textbox", { name: "Title" });
    await userEvent.click(screen.getByRole("button", { name: /^Filters/ }));
    const sheet = screen.getByRole("dialog", { name: "Filters" });
    edgeSwipe(sheet);
    expect(onOpen).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Filters" })).toBeTruthy();
  });

  it("while a dialog is open over a task's detail", async () => {
    const onOpen = tasks("i1");
    await screen.findByRole("textbox", { name: "Title" });
    const dialog = document.createElement("dialog");
    dialog.setAttribute("open", "");
    document.body.append(dialog);
    edgeSwipe(dialog);
    dialog.remove();
    expect(onOpen).not.toHaveBeenCalled();
  });
});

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
