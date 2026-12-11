/**
 * The Pull requests screen and the Inbox show a pull request with one shared
 * component, so a review or merge behaves the same on both. The pane is
 * replaced by a stand-in here: if either screen kept its own copy, the
 * stand-in would not appear on it.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, PullRequest } from "../api";
import inboxSource from "./Inbox.tsx?raw";
import pullRequestsSource from "./PullRequests.tsx?raw";

const api = vi.hoisted(() => ({
  loadPullRequests: vi.fn(),
  loadPullRequestSyncStatus: vi.fn(),
  loadGithubAccount: vi.fn(),
  loadConnections: vi.fn(),
  loadPullRequest: vi.fn(),
  syncPullRequests: vi.fn(),
}));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));
vi.mock("../components/PullRequestPane", () => ({
  default: ({ pr }: { pr: PullRequest }) => <div data-testid="shared-pr-pane">{pr.title}</div>,
}));

import Inbox from "./Inbox";
import PullRequests from "./PullRequests";

const pr = {
  id: "repo1#12",
  repoId: "repo1",
  repoName: "northwind/relay-api",
  number: 12,
  title: "Add retry with backoff",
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
  createdAt: new Date().toISOString(),
  updatedAt: new Date().toISOString(),
  mergedAt: null,
  issue: { id: "issue-7", key: "HUL-7", title: "Retry webhooks", status: "in_review" },
  liveRun: null,
} as PullRequest;

const reviewing = {
  id: "issue-7",
  key: "HUL-7",
  number: 7,
  title: "Retry webhooks",
  status: "in_review",
  prNumber: 12,
  assignee: null,
  pinnedComment: null,
  pinnedCommentId: null,
  blockedBy: null,
  moves: [],
  updatedAt: new Date().toISOString(),
} as unknown as IssueSummary;

beforeEach(() => {
  api.loadPullRequests.mockResolvedValue([pr]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadGithubAccount.mockResolvedValue(null);
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
});

describe("one pull request view for both screens", () => {
  it("the Pull requests screen shows the shared pane", async () => {
    render(<PullRequests onOpenTask={vi.fn()} onOpenSettings={vi.fn()} onOpenConnectors={vi.fn()} onChanged={vi.fn()} />);
    await userEvent.click(await screen.findByRole("button", { name: /Add retry with backoff/ }));
    expect((await screen.findByTestId("shared-pr-pane")).textContent).toBe("Add retry with backoff");
  });

  it("the Inbox shows the same shared pane for a review", async () => {
    render(<Inbox issues={[reviewing]} projects={[]} workflow={null} onOpenTask={vi.fn()} onOpenSettings={vi.fn()} onChanged={vi.fn()} proposals={[]} onProposalsChanged={vi.fn()} />);
    expect((await screen.findByTestId("shared-pr-pane")).textContent).toBe("Add retry with backoff");
  });

  it("neither screen defines its own pull request pane, review box, merge button or diff", () => {
    for (const source of [inboxSource, pullRequestsSource]) {
      expect(source).not.toMatch(/function (PullRequestPane|ReviewBox|MergeButton|LiveDiff)\b/);
    }
  });

  it("the Inbox screen adds no CSS of its own", () => {
    expect(inboxSource).not.toMatch(/import\s+["'][^"']+\.css["']/);
  });
});
