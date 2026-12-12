import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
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
const asking2 = task(2, {
  title: "Name the queue",
  status: "blocked",
  pinnedCommentId: "c-q2",
  pinnedComment: { ...question, id: "c-q2", body: "Which queue name?" },
  updatedAt: minutesAgo(30),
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

/** The rows of the list on the left: each is a button that says whether it is selected. */
const rows = () => screen.queryAllByRole("button").filter((button) => button.hasAttribute("aria-current"));
const selectedRow = () => rows().find((row) => row.getAttribute("aria-current") === "true");

beforeEach(() => {
  api.gql.mockResolvedValue({ resumeIssue: { id: "t1" } });
  api.moveIssue.mockResolvedValue(undefined);
  api.loadPullRequests.mockResolvedValue([pr()]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadGithubAccount.mockResolvedValue({ login: "rez", name: "Rez", avatarUrl: null, tokenHint: "x", validatedAt: null, problems: [] });
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
  api.loadPullRequest.mockResolvedValue(detail());
  api.loadRunnerCapacity.mockResolvedValue(null);
});

describe("Inbox list", () => {
  it("lists questions, then stopped tasks, then reviews, and selects the first", async () => {
    render(<Inbox {...props([reviewing, stopped, asking2, asking])} />);
    await waitFor(() => expect(rows()).toHaveLength(4));
    expect(rows().map((row) => row.textContent?.match(/HUL-\d+/)?.[0])).toEqual(["HUL-1", "HUL-2", "HUL-3", "HUL-7"]);
    expect(selectedRow()?.textContent).toContain("HUL-1");
  });

  it("shows on each row the key, title, kind, who raised it and how long it has waited", async () => {
    render(<Inbox {...props([asking, stopped, reviewing])} />);
    const [q, s, r] = rows();
    expect(q.textContent).toContain("HUL-1");
    expect(q.textContent).toContain("Pick a database");
    expect(q.textContent).toContain("Question");
    expect(q.textContent).toContain("Architect");
    expect(q.textContent).toContain("40 min");
    expect(s.textContent).toContain("Stopped");
    expect(s.textContent).toContain("Hulahoop");
    expect(s.textContent).toContain("20 min");
    expect(r.textContent).toContain("Review");
    expect(r.textContent).toContain("Developer");
    expect(r.textContent).toContain("5 min");
  });

  it("selects another item on a click", async () => {
    render(<Inbox {...props([asking, stopped])} />);
    await userEvent.click(rows()[1]);
    expect(selectedRow()?.textContent).toContain("HUL-3");
    expect(await screen.findByText("The task reached its turn limit of 12 turns.")).toBeTruthy();
  });
});

describe("A question", () => {
  it("shows the question and who asked, and answering resumes the task", async () => {
    const handlers = props([asking, asking2]);
    render(<Inbox {...handlers} />);
    expect(screen.getByText("Postgres or SQLite?")).toBeTruthy();
    expect(screen.getByText("Question from Architect")).toBeTruthy();

    await userEvent.type(screen.getByRole("textbox", { name: "Your answer" }), "Postgres");
    await userEvent.click(screen.getByRole("button", { name: "Answer and resume" }));
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
    const [mutation, variables] = api.gql.mock.calls.at(-1)!;
    expect(mutation).toContain("resumeIssue");
    expect(variables).toEqual({ id: "t1", answer: "Postgres" });
  });

  it("drops the answered item and selects the next one", async () => {
    const handlers = props([asking, asking2, stopped]);
    const { rerender } = render(<Inbox {...handlers} />);
    expect(selectedRow()?.textContent).toContain("HUL-1");

    rerender(<Inbox {...handlers} issues={[{ ...asking, status: "todo" }, asking2, stopped]} />);
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(rows().some((row) => row.textContent?.includes("HUL-1"))).toBe(false);
    expect(selectedRow()?.textContent).toContain("HUL-2");
    expect(screen.getByText("Which queue name?")).toBeTruthy();
  });

  it("selects the new last item when the last one leaves", async () => {
    const handlers = props([asking, asking2]);
    const { rerender } = render(<Inbox {...handlers} />);
    await userEvent.click(rows()[1]);
    rerender(<Inbox {...handlers} issues={[asking, { ...asking2, status: "in_progress" }]} />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(selectedRow()?.textContent).toContain("HUL-1");
  });

  it("links back to the task", async () => {
    const handlers = props([asking]);
    render(<Inbox {...handlers} />);
    await userEvent.click(screen.getByRole("button", { name: /Open task HUL-1/ }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith("t1");
  });
});

describe("A stopped task", () => {
  it("shows the server's reason and one move per workflow move from Blocked", async () => {
    const handlers = props([stopped]);
    render(<Inbox {...handlers} />);
    expect(screen.getByText("The task reached its turn limit of 12 turns.")).toBeTruthy();
    expect(screen.getByText("Hulahoop stopped the task")).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Your answer" })).toBeNull();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Move to Todo" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Move to In progress" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Move to Blocked" })).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Move to In progress" }));
    expect(api.moveIssue).toHaveBeenCalledWith("t3", "in_progress");
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
  });

  it("says so when the workflow declares no moves from Blocked", async () => {
    render(<Inbox {...props([{ ...stopped, moves: ["blocked"] }])} />);
    expect(screen.getByText(/The workflow declares no moves from here/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Move to / })).toBeNull();
  });

  it("links back to the task", async () => {
    const handlers = props([stopped]);
    render(<Inbox {...handlers} />);
    await userEvent.click(screen.getByRole("button", { name: /Open task HUL-3/ }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith("t3");
  });
});

// The task's done-when: the Inbox draws the stopped-turn card with the same labels.
describe("A turn a reading stopped", () => {
  const note: Comment = {
    id: "c-r",
    author: "Hulahoop",
    authorType: "server",
    body: "Jev read Mason's closing message as asking you something (0.93), though the turn was recorded as done.",
    pinned: true,
    createdAt: minutesAgo(15),
  };
  const read = task(4, {
    title: "Stopped by a reading",
    status: "blocked",
    pinnedCommentId: "c-r",
    pinnedComment: note,
    blockedBy: note.body,
    moves: ["blocked", "in_progress"],
    updatedAt: minutesAgo(15),
  });

  it("offers Continue to the next agent and Send answer to the stopped one", async () => {
    api.gql.mockImplementation(async (query: string) => {
      if (query.includes("stoppedTurn")) {
        const turn = { runId: "r1", agent: "Mason", nextAgent: "Proofer", reader: "Jev", probability: 0.93, read: "asking you something" };
        return { issue: { id: "t4", stoppedTurn: turn } };
      }
      return {};
    });
    render(<Inbox {...props([read])} />);
    const proceed = await screen.findByRole("button", { name: "Continue to Proofer" });
    const answer = screen.getByRole("button", { name: "Send answer to Mason" }) as HTMLButtonElement;
    expect(proceed.classList.contains("primary")).toBe(true);
    expect(answer.disabled).toBe(true);
    expect(screen.queryByRole("button", { name: "The turn was finished" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
  });
});

describe("The question box uses the thread's question and answer styles", () => {
  it("draws an agent's question with the question style and heading", () => {
    render(<Inbox {...props([asking])} />);
    const box = screen.getByRole("region", { name: "Question from the agent" });
    expect(box.classList.contains("qa-question")).toBe(true);
    expect(box.textContent).toContain("Question from Architect");
  });

  it("draws a stopped task's reason with the reason style", () => {
    render(<Inbox {...props([stopped])} />);
    const box = screen.getByRole("region", { name: "Why the task is blocked" });
    expect(box.classList.contains("qa-reason")).toBe(true);
    expect(box.classList.contains("qa-question")).toBe(false);
  });
});

describe("Work to review", () => {
  it("shows the task's pull request with its checks and no Back button", async () => {
    render(<Inbox {...props([reviewing])} />);
    expect(await screen.findByText(/Add retry with backoff/)).toBeTruthy();
    expect(api.loadPullRequests).toHaveBeenCalledWith("OPEN");
    expect(screen.getByText("CI passing")).toBeTruthy();
    expect(await screen.findByText("src/deliver.ts")).toBeTruthy();
    expect(api.loadPullRequest).toHaveBeenCalledWith("repo1", 12);
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  it("picks the pull request linked to the task, not another open one", async () => {
    api.loadPullRequests.mockResolvedValue([
      pr({ id: "repo1#9", number: 9, title: "Someone else's change", issue: { id: "other", key: "HUL-9", title: "x", status: "in_review" } }),
      pr(),
    ]);
    render(<Inbox {...props([reviewing])} />);
    expect(await screen.findByText(/Add retry with backoff/)).toBeTruthy();
    expect(screen.queryByText(/Someone else's change/)).toBeNull();
  });

  it("approves with the same call as the Pull requests screen", async () => {
    api.reviewPullRequest.mockResolvedValue(detail({ pullRequest: pr({ reviewState: "APPROVED" }) }));
    render(<Inbox {...props([reviewing])} />);
    await screen.findByText("src/deliver.ts");
    await userEvent.click(screen.getByRole("button", { name: "Approve" }));
    expect(api.reviewPullRequest).toHaveBeenCalledWith("repo1", 12, "APPROVE", null);
  });

  it("requests changes with the same call as the Pull requests screen", async () => {
    api.reviewPullRequest.mockResolvedValue(detail());
    render(<Inbox {...props([reviewing])} />);
    await screen.findByText("src/deliver.ts");
    await userEvent.click(screen.getByRole("button", { name: "Request changes" }));
    await userEvent.type(screen.getByRole("textbox", { name: /What should change/ }), "Cap the retries");
    await userEvent.click(screen.getByRole("button", { name: "Send feedback" }));
    expect(api.reviewPullRequest).toHaveBeenCalledWith("repo1", 12, "REQUEST_CHANGES", "Cap the retries");
  });

  it("merges with the same call as the Pull requests screen, then refreshes", async () => {
    api.mergePullRequest.mockResolvedValue(
      pr({ merged: true, state: "closed", reviewState: "MERGED", issue: { id: "issue-7", key: "HUL-7", title: "Retry webhooks", status: "done" } }),
    );
    const handlers = props([reviewing]);
    render(<Inbox {...handlers} />);
    await screen.findByText("src/deliver.ts");
    await userEvent.click(screen.getByRole("button", { name: "Squash and merge" }));
    expect(api.mergePullRequest).toHaveBeenCalledWith("repo1", 12, "SQUASH", "abc");
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
  });

  it("links back to the task", async () => {
    const handlers = props([reviewing]);
    render(<Inbox {...handlers} />);
    await screen.findByText(/Add retry with backoff/);
    await userEvent.click(screen.getByRole("button", { name: "HUL-7" }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith("issue-7");
  });

  it("says when the task has no pull request yet, and still links to it", async () => {
    api.loadPullRequests.mockResolvedValue([]);
    const handlers = props([reviewing]);
    render(<Inbox {...handlers} />);
    expect(await screen.findByText("No pull request for this task yet.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: /Open task HUL-7/ }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith("issue-7");
  });

  it("does not load pull requests when nothing is in review", async () => {
    render(<Inbox {...props([asking, stopped])} />);
    await screen.findByText("Postgres or SQLite?");
    expect(api.loadPullRequests).not.toHaveBeenCalled();
  });
});

describe("Empty", () => {
  it("shows Inbox zero and no list when nothing waits", () => {
    render(<Inbox {...props([task(1, { status: "todo" }), task(2, { status: "done" })])} />);
    expect(screen.getByText("Inbox zero")).toBeTruthy();
    expect(rows()).toEqual([]);
  });
});

// Contract (plan D6, D7, Done when 3): the Inbox shows the blocked sub-task and
// not its parent; a parent blocked on its own with no moves gets no "declares
// no moves" line, which stays for a task without sub-tasks.
describe("a parent blocked by its sub-tasks in the Inbox", () => {
  const subTasks = [{ id: "t192", key: "HUL-192", title: "Wire the webhook", status: "blocked", assignee: null, currentRun: null }];
  const blockedSub = task(192, {
    title: "Wire the webhook",
    status: "blocked",
    pinnedCommentId: "c-s",
    pinnedComment: stop,
    blockedBy: stop.body,
    parent: { id: "t101", key: "HUL-101", priority: "medium" },
    moves: ["blocked", "todo"],
    updatedAt: minutesAgo(20),
  } as Partial<IssueSummary>);
  const parent = task(101, { title: "Checkout", status: "blocked", waitsOnSubTasks: true, subTasks, updatedAt: minutesAgo(15) } as Partial<IssueSummary>);

  it("lists the sub-task's key and not the parent's", () => {
    render(<Inbox {...props([parent, blockedSub])} />);
    expect(rows()).toHaveLength(1);
    expect(rows()[0].textContent).toContain("HUL-192");
    expect(document.body.textContent).not.toContain("HUL-101");
  });

  it("shows no 'declares no moves' line for a parent blocked on its own with no moves", async () => {
    const own = task(101, { ...stopped, id: "t101", key: "HUL-101", number: 101, subTasks, waitsOnSubTasks: false, moves: ["blocked"] } as Partial<IssueSummary>);
    render(<Inbox {...props([own])} />);
    expect(rows()).toHaveLength(1);
    expect(screen.getByText("The task reached its turn limit of 12 turns.")).toBeTruthy();
    expect(screen.queryByText(/declares no moves/)).toBeNull();
  });
});
