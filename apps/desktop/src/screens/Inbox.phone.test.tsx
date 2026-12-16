/**
 * The Inbox at a phone's width: nothing is selected until a row is tapped, the
 * item opens as a pushed detail with a Back button, its actions make the same
 * calls `Inbox.test.tsx` asserts on the Mac, and the detail closes by itself
 * when its item leaves the list.
 */
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Comment, IssueSummary, PullRequest, PullRequestDetail, WorkflowDoc } from "../api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  moveIssue: vi.fn(),
  loadPullRequests: vi.fn(),
  loadPullRequestSyncStatus: vi.fn(),
  loadGithubAccount: vi.fn(),
  loadConnections: vi.fn(),
  loadPullRequest: vi.fn(),
  addPullRequestComment: vi.fn(),
  deletePullRequestComment: vi.fn(),
  reviewPullRequest: vi.fn(),
  mergePullRequest: vi.fn(),
  deletePullRequestBranch: vi.fn(),
  loadRunnerCapacity: vi.fn(),
  addComment: vi.fn(),
}));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import { atPhoneWidth, resetWidth } from "../test/device";
import Inbox from "./Inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const question: Comment = {
  id: "c-q",
  author: "Architect",
  authorType: "agent",
  body: "Postgres or SQLite?",
  pinned: true,
  createdAt: minutesAgo(40),
};

const stop: Comment = {
  id: "c-s",
  author: "server",
  authorType: "server",
  body: "The task reached its turn limit of 12 turns.",
  pinned: true,
  createdAt: minutesAgo(20),
};

const task = (number: number, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "todo",
    priority: "medium",
    projectId: "p1",
    milestoneId: null,
    dueDate: null,
    assignee: null,
    currentRun: null,
    blockedBy: null,
    pinnedCommentId: null,
    pinnedComment: null,
    prNumber: null,
    prUrl: null,
    updatedAt: minutesAgo(10),
    moves: [],
    ...over,
  }) as unknown as IssueSummary;

const asking = task(1, {
  title: "Pick a database",
  status: "blocked",
  pinnedCommentId: "c-q",
  pinnedComment: question,
  blockedBy: question.body,
  updatedAt: minutesAgo(40),
});
const stopped = task(3, {
  title: "Ran out of turns",
  status: "blocked",
  pinnedCommentId: "c-s",
  pinnedComment: stop,
  blockedBy: stop.body,
  moves: ["blocked", "todo", "in_progress"],
  updatedAt: minutesAgo(20),
});
const reviewing = task(7, {
  id: "issue-7",
  title: "Retry webhooks",
  status: "in_review",
  prNumber: 12,
  assignee: { type: "agent", id: "a1", name: "Developer" },
  updatedAt: minutesAgo(5),
});

const section = (status: string, title: string) => ({
  status,
  title,
  owner: "",
  agent: null,
  users: [],
  agents: [],
  anyAgent: false,
  next: null,
  nexts: [],
  transitions: [],
  when: null,
  body: "",
});

const workflow = {
  source: "",
  updatedAt: null,
  errors: [],
  sections: [
    section("todo", "Todo"),
    section("in_progress", "In progress"),
    section("in_review", "In review"),
    section("blocked", "Blocked"),
  ],
} as unknown as WorkflowDoc;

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
  ciState: "PASSING",
  mergeable: "CLEAN",
  behindBy: null,
  canRerunChecks: false,
  canUpdateBranch: false,
  upkeepBlockedReason: null,
  createdAt: minutesAgo(12),
  updatedAt: minutesAgo(12),
  mergedAt: null,
  issue: { id: "issue-7", key: "HUL-7", title: "Retry webhooks", status: "in_review" },
  liveRun: null,
  ...over,
});

const detail = (over: Partial<PullRequestDetail> = {}): PullRequestDetail => ({
  pullRequest: pr(),
  body: null,
  files: [
    { path: "src/deliver.ts", previousPath: null, status: "modified", additions: 1, deletions: 1, patch: "@@ -1,2 +1,2 @@\n keep\n-old\n+new" },
  ],
  comments: [],
  reviews: [],
  checks: [],
  mergeMethods: ["MERGE", "SQUASH", "REBASE"],
  lastMergeMethod: "SQUASH",
  canReview: true,
  reviewBlockedReason: null,
  canApprove: true,
  approveBlockedReason: null,
  canMerge: true,
  mergeBlockedReason: null,
  canDeleteBranch: false,
  ...over,
});

function props(issues: IssueSummary[]) {
  return { issues, projects: [], workflow, onOpenTask: vi.fn(), onOpenSettings: vi.fn(), onChanged: vi.fn(), proposals: [], onProposalsChanged: vi.fn().mockResolvedValue(undefined) };
}

/** The rows of the list: each is a button that says whether it is selected. */
const rows = () => screen.queryAllByRole("button").filter((button) => button.hasAttribute("aria-current"));
const rowFor = (key: string) => rows().find((row) => row.textContent?.includes(key)) as HTMLElement;
const pushed = () => document.querySelector<HTMLElement>(".split-pane-detail.pushed");
const back = () => document.querySelector<HTMLElement>(".split-pane-back");

beforeEach(() => {
  atPhoneWidth();
  api.gql.mockResolvedValue({ resumeIssue: { id: "t1" } });
  api.moveIssue.mockResolvedValue(undefined);
  api.loadPullRequests.mockResolvedValue([pr()]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadGithubAccount.mockResolvedValue({ login: "rez", name: "Rez", avatarUrl: null, tokenHint: "x", validatedAt: null, problems: [] });
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
  api.loadPullRequest.mockResolvedValue(detail());
  api.loadRunnerCapacity.mockResolvedValue(null);
});
afterEach(() => resetWidth());

describe("the Inbox list on a phone", () => {
  it("shows the list and no detail until a row is tapped", async () => {
    render(<Inbox {...props([reviewing, stopped, asking])} />);
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(document.querySelector(".split-pane.pushes")).toBeTruthy();
    expect(pushed()).toBeNull();
    expect(back()).toBeNull();
    expect(rows().some((row) => row.getAttribute("aria-current") === "true")).toBe(false);
    expect(screen.queryByText("Postgres or SQLite?")).toBeNull();
    expect(screen.queryByRole("textbox", { name: "Your answer" })).toBeNull();
  });

  it("goes back to the list from Back, with the list still there", async () => {
    render(<Inbox {...props([asking, stopped])} />);
    await userEvent.click(rowFor("HUL-1"));
    expect(pushed()).toBeTruthy();
    expect(back()?.textContent).toContain("Inbox");
    await userEvent.click(back()!);
    expect(pushed()).toBeNull();
    expect(rows()).toHaveLength(2);
    expect(screen.queryByText("Postgres or SQLite?")).toBeNull();
  });
});

describe("a blocked agent's question on a phone", () => {
  it("opens with Back and the answer form, and answering resumes the task as on the Mac", async () => {
    const handlers = props([asking, stopped]);
    render(<Inbox {...handlers} />);
    await userEvent.click(rowFor("HUL-1"));
    expect(back()).toBeTruthy();
    expect(pushed()?.textContent).toContain("Postgres or SQLite?");

    await userEvent.type(screen.getByRole("textbox", { name: "Your answer" }), "Postgres");
    await userEvent.click(screen.getByRole("button", { name: "Answer and resume" }));
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
    const [mutation, variables] = api.gql.mock.calls.at(-1)!;
    expect(mutation).toContain("resumeIssue");
    expect(variables).toEqual({ id: "t1", answer: "Postgres" });
  });

  it("closes the detail by itself when the answered item leaves the list", async () => {
    const handlers = props([asking, stopped]);
    const { rerender } = render(<Inbox {...handlers} />);
    await userEvent.click(rowFor("HUL-1"));
    expect(pushed()).toBeTruthy();

    rerender(<Inbox {...handlers} issues={[{ ...asking, status: "todo" }, stopped]} />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(pushed()).toBeNull();
    expect(back()).toBeNull();
    // The next item is not opened in its place: the person is back on the list.
    expect(screen.queryByText("The task reached its turn limit of 12 turns.")).toBeNull();
  });
});

describe("a stopped task on a phone", () => {
  it("opens with its moves, and a move calls the same operation as on the Mac", async () => {
    const handlers = props([asking, stopped]);
    render(<Inbox {...handlers} />);
    await userEvent.click(rowFor("HUL-3"));
    expect(back()).toBeTruthy();
    expect(pushed()?.textContent).toContain("The task reached its turn limit of 12 turns.");

    await userEvent.click(screen.getByRole("button", { name: "Move to In progress" }));
    expect(api.moveIssue).toHaveBeenCalledWith("t3", "in_progress");
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
  });
});

describe("work to review on a phone", () => {
  it("opens the pull request, and Approve calls the same operation as on the Mac", async () => {
    api.reviewPullRequest.mockResolvedValue(detail({ pullRequest: pr({ reviewState: "APPROVED" }) }));
    render(<Inbox {...props([asking, reviewing])} />);
    await userEvent.click(rowFor("HUL-7"));
    expect(back()).toBeTruthy();
    await screen.findByText("src/deliver.ts");
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(api.reviewPullRequest).toHaveBeenCalledWith("repo1", 12, "APPROVE", null);
  });

  it("merges with the same operation as on the Mac", async () => {
    api.mergePullRequest.mockResolvedValue(
      pr({ merged: true, state: "closed", reviewState: "MERGED", issue: { id: "issue-7", key: "HUL-7", title: "Retry webhooks", status: "done" } }),
    );
    const handlers = props([reviewing]);
    render(<Inbox {...handlers} />);
    await userEvent.click(rowFor("HUL-7"));
    await screen.findByText("src/deliver.ts");
    await userEvent.click(screen.getByRole("button", { name: "Squash and merge" }));
    expect(api.mergePullRequest).toHaveBeenCalledWith("repo1", 12, "SQUASH", "abc");
  });
});

describe("Back on a phone stays outside what scrolls", () => {
  const scroller = () => pushed()?.querySelector<HTMLElement>(":scope > .split-pane-scroll") ?? null;

  it("for a task's pane", async () => {
    render(<Inbox {...props([asking, stopped])} />);
    await userEvent.click(rowFor("HUL-1"));
    expect(back()).toBeTruthy();
    expect(scroller(), "a .split-pane-scroll in the pushed detail").toBeTruthy();
    expect(scroller()!.textContent).toContain("Postgres or SQLite?");
    expect(scroller()!.contains(back())).toBe(false);
  });

  it("for a pull request's pane", async () => {
    render(<Inbox {...props([asking, reviewing])} />);
    await userEvent.click(rowFor("HUL-7"));
    await screen.findByText("src/deliver.ts");
    expect(back()).toBeTruthy();
    expect(scroller(), "a .split-pane-scroll in the pushed detail").toBeTruthy();
    expect(scroller()!.textContent).toContain("src/deliver.ts");
    expect(scroller()!.contains(back())).toBe(false);
  });
});
