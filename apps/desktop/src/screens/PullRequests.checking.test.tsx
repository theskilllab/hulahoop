import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PullRequest, PullRequestDetail } from "../api";

const api = vi.hoisted(() => ({
  loadPullRequests: vi.fn(),
  loadPullRequestSyncStatus: vi.fn(),
  loadGithubAccount: vi.fn(),
  loadConnections: vi.fn(),
  loadPullRequest: vi.fn(),
  syncPullRequests: vi.fn(),
  addPullRequestComment: vi.fn(),
  deletePullRequestComment: vi.fn(),
  reviewPullRequest: vi.fn(),
  mergePullRequest: vi.fn(),
  deletePullRequestBranch: vi.fn(),
}));

vi.mock("../api", () => api);
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import PullRequests from "./PullRequests";

const CHECKING = "Checking for conflicts with main…";
const UNCONFIRMED = "The conflict check with main could not be confirmed. GitHub will refuse the merge if the branch conflicts.";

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
  createdAt: new Date(Date.now() - 12 * 60_000).toISOString(),
  updatedAt: new Date(Date.now() - 12 * 60_000).toISOString(),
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

/** What the server answers while a pull request's conflict check is open. */
const checking = () =>
  detail({
    pullRequest: pr({ mergeable: "CHECKING" }),
    canApprove: false,
    approveBlockedReason: CHECKING,
    canMerge: false,
    mergeBlockedReason: CHECKING,
  });

const account = { login: "rez", name: "Rez", avatarUrl: null, tokenHint: "github_pat_…a1B2", validatedAt: new Date().toISOString(), problems: [] };

function props() {
  return { onOpenTask: vi.fn(), onOpenSettings: vi.fn(), onOpenConnectors: vi.fn(), onChanged: vi.fn() };
}

async function openFirst() {
  await userEvent.click(await screen.findByRole("button", { name: /Add retry with backoff/ }));
  await screen.findByText("src/deliver.ts");
}

const button = (name: string) => screen.getByRole("button", { name }) as HTMLButtonElement;

beforeEach(() => {
  api.loadPullRequests.mockResolvedValue([pr()]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadGithubAccount.mockResolvedValue(account);
  api.loadPullRequest.mockResolvedValue(detail());
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
  api.syncPullRequests.mockResolvedValue(undefined);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Conflict chip in the list", () => {
  it("says the check is in progress, not the old answer", async () => {
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CHECKING" })]);
    render(<PullRequests {...props()} />);
    const row = await screen.findByRole("button", { name: /Add retry with backoff/ });
    const chip = within(row).getByText("Checking for conflicts…");
    expect(chip.className).toBe("chip");
    expect(within(row).queryByText("Conflicts")).toBeNull();
  });

  it("warns when the check could not be confirmed", async () => {
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "UNCONFIRMED" })]);
    render(<PullRequests {...props()} />);
    const row = await screen.findByRole("button", { name: /Add retry with backoff/ });
    const chip = within(row).getByText("Conflicts not confirmed");
    expect(chip.className).toBe("chip warn");
    expect(chip.getAttribute("title")).toBe("GitHub has not said whether this conflicts with main");
  });

  it("still says Conflicts for a conflict, and nothing for a clean one", async () => {
    api.loadPullRequests.mockResolvedValue([
      pr({ mergeable: "CONFLICTING" }),
      pr({ id: "repo1#13", number: 13, title: "Clean one", mergeable: "CLEAN" }),
    ]);
    render(<PullRequests {...props()} />);
    const row = await screen.findByRole("button", { name: /Add retry with backoff/ });
    expect(within(row).getByText("Conflicts")).toBeTruthy();
    const clean = screen.getByRole("button", { name: /Clean one/ });
    expect(within(clean).queryByText(/Conflicts|Checking/)).toBeNull();
  });
});

describe("List refresh while checking", () => {
  const delays = (spy: { mock: { calls: unknown[][] } }) => spy.mock.calls.map((call) => call[1]);

  it("reads the cache every 3 s while a row is checking", async () => {
    const interval = vi.spyOn(window, "setInterval");
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CHECKING" })]);
    render(<PullRequests {...props()} />);
    await screen.findByRole("button", { name: /Add retry with backoff/ });
    await waitFor(() => expect(delays(interval)).toContain(3_000));
  });

  it("keeps to 15 s when nothing is checking", async () => {
    const interval = vi.spyOn(window, "setInterval");
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "UNCONFIRMED" })]);
    render(<PullRequests {...props()} />);
    await screen.findByRole("button", { name: /Add retry with backoff/ });
    await waitFor(() => expect(delays(interval)).toContain(15_000));
    expect(delays(interval)).not.toContain(3_000);
  });
});

describe("Pane while checking", () => {
  it("shows the line and holds Approve and Merge with the reason, not Request changes", async () => {
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CHECKING" })]);
    api.loadPullRequest.mockResolvedValue(checking());
    render(<PullRequests {...props()} />);
    await openFirst();

    const line = screen.getByText(CHECKING);
    expect(line.getAttribute("role")).toBe("status");
    expect(screen.getAllByText(CHECKING)).toHaveLength(1);
    expect(screen.queryByText(/must be resolved/)).toBeNull();

    expect(button("Approve").disabled).toBe(true);
    expect(button("Approve").title).toBe(CHECKING);
    expect(button("Squash and merge").disabled).toBe(true);
    expect(button("Squash and merge").title).toBe(CHECKING);
    expect(button("Request changes").disabled).toBe(false);
  });

  it("holds them while the list says checking, though an older detail said clean", async () => {
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CHECKING" })]);
    api.loadPullRequest.mockResolvedValue(detail());
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(screen.getByText(CHECKING)).toBeTruthy();
    expect(button("Approve").disabled).toBe(true);
    expect(button("Squash and merge").disabled).toBe(true);
  });

  it("gives the buttons back when the list sees the answer", async () => {
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CHECKING" })]);
    api.loadPullRequest.mockResolvedValue(checking());
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(button("Approve").disabled).toBe(true);
    const loads = api.loadPullRequest.mock.calls.length;

    // Same updatedAt and head: only the conflict check changed.
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CLEAN" })]);
    api.loadPullRequest.mockResolvedValue(detail());
    await userEvent.click(screen.getByRole("button", { name: /Sync/ }));
    await waitFor(() => expect(button("Approve").disabled).toBe(false));
    expect(api.loadPullRequest.mock.calls.length).toBeGreaterThan(loads);
    expect(button("Squash and merge").disabled).toBe(false);
    expect(screen.queryByText(CHECKING)).toBeNull();
  });

  it("says the check could not be confirmed and leaves both buttons on", async () => {
    const unconfirmed = pr({ mergeable: "UNCONFIRMED" });
    api.loadPullRequests.mockResolvedValue([unconfirmed]);
    api.loadPullRequest.mockResolvedValue(detail({ pullRequest: unconfirmed }));
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(screen.getByText(UNCONFIRMED)).toBeTruthy();
    expect(button("Approve").disabled).toBe(false);
    expect(button("Squash and merge").disabled).toBe(false);
  });

  it("follows the server when it holds Approve for another reason", async () => {
    api.loadPullRequest.mockResolvedValue(detail({ canApprove: false, approveBlockedReason: "Not yet" }));
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(button("Approve").disabled).toBe(true);
    expect(button("Approve").title).toBe("Not yet");
    expect(button("Request changes").disabled).toBe(false);
  });
});
