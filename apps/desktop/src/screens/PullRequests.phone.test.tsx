/**
 * Pull requests at a phone's width, rendered as App renders them there:
 * without the Settings and Connectors openers, since a phone has neither
 * screen. The filters, the list, a pull request's detail with its diff,
 * line comments and actions, and Merge following the Mac's rule, which the
 * same fixtures give at the Mac width too.
 */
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

import { atPhoneWidth, resetWidth } from "../test/device";
import PullRequests from "./PullRequests";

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

const account = { login: "rez", name: "Rez", avatarUrl: null, tokenHint: "github_pat_…a1B2", validatedAt: new Date().toISOString(), problems: [] };
const NO_TOKEN = "Add your GitHub token in Settings → Personal";
const CHECKING = "Checking for conflicts with main…";

/** The props App passes on a phone: no Settings, no Connectors. */
const phoneProps = () => ({ onOpenTask: vi.fn(), onChanged: vi.fn() });
const macProps = () => ({ ...phoneProps(), onOpenSettings: vi.fn(), onOpenConnectors: vi.fn() });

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
afterEach(() => resetWidth());

describe("Pull requests on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("shows the six filters and the list", async () => {
    render(<PullRequests {...phoneProps()} />);
    expect(await screen.findByRole("button", { name: /Add retry with backoff/ })).toBeTruthy();
    const filters = screen.getByRole("group", { name: "Filter" });
    expect(within(filters).getAllByRole("button").map((entry) => entry.textContent)).toEqual([
      "Open",
      "Needs my review",
      "Mine",
      "By agents",
      "Failing CI",
      "Merged",
    ]);
  });

  it("opens a pull request with Back, the diff, a line's comment button, Request changes, Approve and Merge", async () => {
    const { container } = render(<PullRequests {...phoneProps()} />);
    await openFirst();
    expect((container.querySelector(".prsplit") as HTMLElement).classList.contains("showdetail")).toBe(true);
    expect(button("Back")).toBeTruthy();
    expect(screen.getByText("src/deliver.ts")).toBeTruthy();
    expect(button("Comment on line 2 of src/deliver.ts")).toBeTruthy();
    expect(button("Request changes")).toBeTruthy();
    expect(button("Approve")).toBeTruthy();
    expect(button("Squash and merge")).toBeTruthy();
  });

  it("returns to the list from Back", async () => {
    const { container } = render(<PullRequests {...phoneProps()} />);
    await openFirst();
    await userEvent.click(button("Back"));
    expect((container.querySelector(".prsplit") as HTMLElement).classList.contains("showdetail")).toBe(false);
    expect(screen.getByRole("button", { name: /Add retry with backoff/ })).toBeTruthy();
  });
});

describe.each([
  ["on a phone", atPhoneWidth, phoneProps],
  ["at the Mac width", () => {}, macProps],
] as const)("Merge follows the Mac rule %s", (_, width, props) => {
  beforeEach(() => width());

  it("is disabled with the reason shown as text when it cannot merge", async () => {
    api.loadPullRequest.mockResolvedValue(detail({ canMerge: false, mergeBlockedReason: "Waiting for an approving review" }));
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(button("Squash and merge").disabled).toBe(true);
    expect(button("Squash and merge").title).toBe("Waiting for an approving review");
    expect(screen.getByText("Waiting for an approving review")).toBeTruthy();
  });

  it("is enabled when it can merge and a method is chosen, and merges with it", async () => {
    api.mergePullRequest.mockResolvedValue(pr({ merged: true, state: "closed", reviewState: "MERGED" }));
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(button("Squash and merge").disabled).toBe(false);
    await userEvent.click(button("Squash and merge"));
    await waitFor(() => expect(api.mergePullRequest).toHaveBeenCalledWith("repo1", 12, "SQUASH", "abc"));
  });

  it("is disabled while the conflict check is open", async () => {
    api.loadPullRequests.mockResolvedValue([pr({ mergeable: "CHECKING" })]);
    api.loadPullRequest.mockResolvedValue(
      detail({ pullRequest: pr({ mergeable: "CHECKING" }), canApprove: false, approveBlockedReason: CHECKING, canMerge: false, mergeBlockedReason: CHECKING }),
    );
    render(<PullRequests {...props()} />);
    await openFirst();
    expect(button("Squash and merge").disabled).toBe(true);
    expect(button("Squash and merge").title).toBe(CHECKING);
  });
});

describe("Without the Settings opener, as on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("says the token is added on the Mac and offers no Settings link", async () => {
    api.loadGithubAccount.mockResolvedValue(null);
    render(<PullRequests {...phoneProps()} />);
    expect(await screen.findByText("Add your GitHub token on your Mac to review and merge from here.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Settings/ })).toBeNull();
  });

  it("still shows why review and merge are off, with no Open Settings", async () => {
    api.loadGithubAccount.mockResolvedValue(null);
    api.loadPullRequest.mockResolvedValue(detail({ canReview: false, reviewBlockedReason: NO_TOKEN, canMerge: false, mergeBlockedReason: NO_TOKEN }));
    render(<PullRequests {...phoneProps()} />);
    await openFirst();
    expect(button("Squash and merge").disabled).toBe(true);
    expect(screen.getByText(new RegExp(NO_TOKEN))).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Open Settings" })).toBeNull();
  });

  it("says where to connect GitHub, with no buttons", async () => {
    api.loadPullRequests.mockResolvedValue([]);
    api.loadGithubAccount.mockResolvedValue(null);
    api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: null, problems: [] });
    api.loadConnections.mockResolvedValue([{ id: "github", connected: false }]);
    const { container } = render(<PullRequests {...phoneProps()} />);
    await screen.findByText("GitHub isn’t connected");
    const block = container.querySelector(".pr-noaccess") as HTMLElement;
    expect(block.textContent).toContain(
      "Connect GitHub, or add your own GitHub token, on your Mac to see your pull requests and the diffs agents are working on.",
    );
    expect(within(block).queryAllByRole("button")).toEqual([]);
  });
});
