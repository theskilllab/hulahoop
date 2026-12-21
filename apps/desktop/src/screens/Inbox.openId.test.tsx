/**
 * The Inbox opened from a tapped notification: `openId` names the item to show.
 * A listed item opens, on a phone as the pushed detail and on the Mac as the
 * selected row; an item no longer listed leaves the list as it is. Either way
 * `onOpened` is called, so the item is not opened a second time.
 */
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Comment, IssueSummary, WorkflowDoc } from "../api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  moveIssue: vi.fn(),
  loadPullRequests: vi.fn(),
  loadPullRequestSyncStatus: vi.fn(),
  loadRunnerCapacity: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import { atPhoneWidth, resetWidth } from "../test/device";
import Inbox from "./Inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const pin = (id: string, authorType: string, body: string): Comment => ({
  id,
  author: authorType === "agent" ? "Architect" : "server",
  authorType,
  body,
  pinned: true,
  createdAt: minutesAgo(30),
});

const task = (number: number, over: Partial<IssueSummary>): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "blocked",
    priority: "medium",
    projectId: "p1",
    assignee: null,
    currentRun: null,
    blockedBy: null,
    pinnedCommentId: null,
    pinnedComment: null,
    lumiQuestion: null,
    prNumber: null,
    updatedAt: minutesAgo(10),
    moves: ["todo", "in_progress"],
    ...over,
  }) as unknown as IssueSummary;

const asking = task(1, { pinnedCommentId: "c-q", pinnedComment: pin("c-q", "agent", "Postgres or SQLite?"), updatedAt: minutesAgo(40) });
const stopped = task(3, { pinnedCommentId: "c-s", pinnedComment: pin("c-s", "server", "The task reached its turn limit."), updatedAt: minutesAgo(20) });
const workflow = { source: "", updatedAt: null, errors: [], sections: [] } as unknown as WorkflowDoc;

function props(openId: string | null) {
  return {
    issues: [asking, stopped],
    projects: [],
    workflow,
    onOpenTask: vi.fn(),
    onOpenSettings: vi.fn(),
    onChanged: vi.fn(),
    proposals: [],
    onProposalsChanged: vi.fn().mockResolvedValue(undefined),
    openId,
    onOpened: vi.fn(),
  };
}

const rows = () => screen.queryAllByRole("button").filter((button) => button.hasAttribute("aria-current"));
const current = () => rows().find((row) => row.getAttribute("aria-current") === "true")?.textContent ?? null;
const pushed = () => document.querySelector<HTMLElement>(".split-pane-detail.pushed");

beforeEach(() => {
  api.gql.mockResolvedValue({});
  api.loadPullRequests.mockResolvedValue([]);
  api.loadPullRequestSyncStatus.mockResolvedValue({ syncedAt: new Date().toISOString(), problems: [] });
  api.loadRunnerCapacity.mockResolvedValue(null);
});
afterEach(() => resetWidth());

describe("the Inbox opened on an item on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("opens a listed item as the pushed detail and says it did", async () => {
    const handlers = props("t3");
    render(<Inbox {...handlers} />);
    await waitFor(() => expect(pushed()?.textContent ?? "").toContain("The task reached its turn limit."));
    expect(handlers.onOpened).toHaveBeenCalled();
  });

  it("stays on the list for an item no longer listed, and still says it is done", async () => {
    const handlers = props("t9");
    render(<Inbox {...handlers} />);
    await waitFor(() => expect(handlers.onOpened).toHaveBeenCalled());
    expect(rows()).toHaveLength(2);
    expect(pushed()).toBeNull();
  });
});

describe("the Inbox opened on an item on the Mac", () => {
  it("selects the listed item instead of the first row", async () => {
    const handlers = props("t3");
    render(<Inbox {...handlers} />);
    await waitFor(() => expect(current()).toContain("HUL-3"));
    expect(screen.getByText("The task reached its turn limit.")).toBeTruthy();
    expect(handlers.onOpened).toHaveBeenCalled();
  });

  it("keeps the first row for an item no longer listed", async () => {
    const handlers = props("ask:t9");
    render(<Inbox {...handlers} />);
    await waitFor(() => expect(handlers.onOpened).toHaveBeenCalled());
    expect(current()).toContain("HUL-1");
  });
});
