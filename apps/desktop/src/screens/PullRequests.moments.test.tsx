import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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

function props() {
  return { onOpenTask: vi.fn(), onOpenSettings: vi.fn(), onOpenConnectors: vi.fn(), onChanged: vi.fn() };
}

/** This second, as the server writes it, and its local wording: the same local day as now. */
function soon() {
  const at = new Date();
  at.setMilliseconds(0);
  return {
    token: `{at:${at.toISOString().replace(".000Z", "Z")}}`,
    local: at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" }),
  };
}

beforeEach(() => {
  vi.stubEnv("TZ", "Asia/Jakarta");
  api.loadPullRequests.mockResolvedValue([]);
  api.loadGithubAccount.mockResolvedValue(null);
  api.loadConnections.mockResolvedValue([{ id: "github", connected: true }]);
  api.syncPullRequests.mockResolvedValue(undefined);
});

afterEach(() => {
  vi.unstubAllEnvs();
});

describe("PullRequests sync problems", () => {
  it("words the rate limit's moment in the device's clock", async () => {
    const { token, local } = soon();
    api.loadPullRequestSyncStatus.mockResolvedValue({
      syncedAt: null,
      problems: [`GitHub's rate limit was reached; syncing again after ${token}`],
    });
    render(<PullRequests {...props()} />);
    expect(await screen.findByText(`GitHub's rate limit was reached; syncing again after ${local}`)).toBeTruthy();
    expect(screen.queryByText(/\{at:/)).toBeNull();
  });
});
