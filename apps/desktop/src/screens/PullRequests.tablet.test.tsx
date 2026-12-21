/**
 * Pull requests at 820 on a tablet (iPad plan D9, D13, P3): the first pull
 * request shows beside the list without a click, in a detail pane titled
 * "Pull request" and with no Back; its close button removes the detail and
 * sets `nodetail`; a row brings it back; a closed screen stays closed.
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
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import { atTablet, leaveTablet } from "../test/tablet";
import PullRequests from "./PullRequests";

const pr = (number: number, title: string): PullRequest =>
  ({
    id: `repo1#${number}`,
    repoId: "repo1",
    repoName: "northwind/relay-api",
    number,
    title,
    url: `https://github.com/northwind/relay-api/pull/${number}`,
    state: "open",
    draft: false,
    merged: false,
    authorLogin: "ada-bot",
    authorAvatarUrl: null,
    byAgent: true,
    headRef: `hul-${number}`,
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
  }) as unknown as PullRequest;

const first = pr(12, "Add retry with backoff to webhook delivery");
const second = pr(13, "Log every delivery attempt");

const detailOf = (pullRequest: PullRequest): PullRequestDetail =>
  ({
    pullRequest,
    body: null,
    files: [{ path: `src/pr${pullRequest.number}.ts`, previousPath: null, status: "modified", additions: 1, deletions: 1, patch: "@@ -1,2 +1,2 @@\n keep\n-old\n+new" }],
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
  }) as unknown as PullRequestDetail;

const split = () => document.querySelector(".prsplit") as HTMLElement;
const detail = () => document.querySelector<HTMLElement>(".prdetail");
const closeButton = () => screen.queryByRole("button", { name: "Close Pull requests detail" });
const row = (title: RegExp) => screen.getByRole("button", { name: title });
const current = () => [...document.querySelectorAll(".prrow")].filter((node) => node.getAttribute("aria-current") === "true");

function renderScreen() {
  return render(<PullRequests onOpenTask={vi.fn()} onChanged={vi.fn()} />);
}

beforeEach(async () => {
  api.loadPullRequests.mockResolvedValue([first, second]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadGithubAccount.mockResolvedValue(null);
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
  api.loadPullRequest.mockImplementation((_repoId: string, number: number) => Promise.resolve(detailOf(number === second.number ? second : first)));
  api.syncPullRequests.mockResolvedValue(undefined);
  await atTablet();
});
afterEach(() => leaveTablet());

describe("Pull requests on a tablet", () => {
  it("shows the first pull request beside the list without a click", async () => {
    renderScreen();
    await screen.findByText("src/pr12.ts");
    const pane = detail()?.querySelector(".detail-pane") as HTMLElement;
    expect(pane).toBeTruthy();
    expect(pane.querySelector(".detail-pane-title")?.textContent).toBe("Pull request");
    expect(within(pane).getByRole("button", { name: "Close Pull requests detail" })).toBeTruthy();
    expect(current()).toHaveLength(1);
    expect(current()[0].getAttribute("data-pr")).toBe(first.id);
    expect(split().classList.contains("nodetail")).toBe(false);
  });

  it("has no Back button, after a row is picked too", async () => {
    renderScreen();
    await screen.findByText("src/pr12.ts");
    await userEvent.click(row(/Log every delivery attempt/));
    await screen.findByText("src/pr13.ts");
    expect(screen.queryByRole("button", { name: /\bback\b/i })).toBeNull();
    expect(document.querySelector(".prback")).toBeNull();
  });

  it("removes the detail on close and sets nodetail", async () => {
    renderScreen();
    await screen.findByText("src/pr12.ts");
    await userEvent.click(closeButton()!);
    expect(detail()).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(current()).toHaveLength(0);
    expect(screen.getAllByRole("button", { name: /Add retry|Log every/ })).toHaveLength(2);
  });

  it("brings the detail back with the picked row", async () => {
    renderScreen();
    await screen.findByText("src/pr12.ts");
    await userEvent.click(closeButton()!);
    await userEvent.click(row(/Log every delivery attempt/));
    await screen.findByText("src/pr13.ts");
    expect(split().classList.contains("nodetail")).toBe(false);
    expect(closeButton()).toBeTruthy();
    expect(current()[0]?.getAttribute("data-pr")).toBe(second.id);
  });

  it("is still closed after leaving the screen and coming back", async () => {
    const view = renderScreen();
    await screen.findByText("src/pr12.ts");
    await userEvent.click(closeButton()!);
    view.unmount();
    renderScreen();
    await screen.findByRole("button", { name: /Add retry/ });
    await waitFor(() => expect(split().classList.contains("nodetail")).toBe(true));
    expect(detail()).toBeNull();
  });
});
