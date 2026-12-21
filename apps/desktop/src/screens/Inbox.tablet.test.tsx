/**
 * The Inbox at 820 on a tablet (iPad plan D9): the first item shows beside
 * the list in a detail pane titled Inbox; its close button removes the detail
 * and sets `nodetail`, with no row marked; picking a row brings it back; a
 * closed Inbox stays closed after leaving the screen; the filed line sits in
 * the list, as on the phone.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, WorkflowDoc } from "../api";
import type { ProposalOutcome, TaskProposal } from "../proposals";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  moveIssue: vi.fn(),
  loadPullRequests: vi.fn(),
  loadRunnerCapacity: vi.fn(),
}));
const calls = vi.hoisted(() => ({ acceptProposals: vi.fn(), dismissProposals: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
vi.mock("../proposals", async (importOriginal) => ({ ...(await importOriginal<typeof import("../proposals")>()), ...calls }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import { atTablet, leaveTablet } from "../test/tablet";
import Inbox from "./Inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const blocked = (number: number, body: string, age: number): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "blocked",
    priority: "medium",
    projectId: "p1",
    milestoneId: null,
    dueDate: null,
    assignee: null,
    currentRun: null,
    blockedBy: body,
    pinnedCommentId: `c${number}`,
    pinnedComment: { id: `c${number}`, author: "Architect", authorType: "agent", body, pinned: true, createdAt: minutesAgo(age) },
    prNumber: null,
    prUrl: null,
    updatedAt: minutesAgo(age),
    moves: [],
  }) as unknown as IssueSummary;

const asking = blocked(1, "Postgres or SQLite?", 40);
const other = blocked(2, "Which region?", 20);

const proposal: TaskProposal = {
  id: "p1",
  title: "Retry a failed upload",
  body: "The upload gives up on the first error.",
  reason: "Seen in the log",
  state: "open",
  createdAt: minutesAgo(90),
  projectId: "p1",
  proposedBy: "Reviewer",
  fromTask: { id: "t9", key: "HUL-9", title: "Checkout page" },
  task: null,
};
const accepted: ProposalOutcome = { id: "p1", state: "accepted", error: null, task: { id: "new-20", key: "HUL-20", title: "Filed 20" } };

const workflow = { source: "", updatedAt: null, errors: [], sections: [] } as unknown as WorkflowDoc;

function props(issues: IssueSummary[], proposals: TaskProposal[] = []) {
  return {
    issues,
    proposals,
    projects: [{ id: "p1", name: "Shop", prefix: "SHP", color: null, repos: [] }] as never,
    workflow,
    onOpenTask: vi.fn(),
    onOpenSettings: vi.fn(),
    onChanged: vi.fn(),
    onProposalsChanged: vi.fn().mockResolvedValue(undefined),
  };
}

const rows = () => screen.queryAllByRole("button").filter((button) => button.hasAttribute("aria-current"));
const rowFor = (key: string) => rows().find((row) => row.textContent?.includes(key)) as HTMLElement;
const marked = () => rows().filter((row) => row.getAttribute("aria-current") === "true");
const split = () => document.querySelector(".split-pane") as HTMLElement;
const detail = () => document.querySelector<HTMLElement>(".split-pane-detail");
const closeButton = () => screen.queryByRole("button", { name: "Close Inbox detail" });

beforeEach(async () => {
  api.gql.mockResolvedValue({});
  api.loadPullRequests.mockResolvedValue([]);
  api.loadRunnerCapacity.mockResolvedValue(null);
  calls.acceptProposals.mockReset();
  await atTablet();
});
afterEach(() => leaveTablet());

describe("the Inbox on a tablet", () => {
  it("shows the first item beside the list, in a pane titled Inbox with a close button", async () => {
    render(<Inbox {...props([asking, other])} />);
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(document.querySelector(".split-pane.pushes")).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(false);
    const pane = detail()?.querySelector(".detail-pane") as HTMLElement;
    expect(pane).toBeTruthy();
    expect(pane.querySelector(".detail-pane-title")?.textContent).toBe("Inbox");
    expect(within(pane).getByRole("button", { name: "Close Inbox detail" })).toBeTruthy();
    expect(within(pane).getByText("Postgres or SQLite?")).toBeTruthy();
    expect(marked().map((row) => row.textContent?.includes("HUL-1"))).toEqual([true]);
    expect(document.querySelector(".split-pane-back")).toBeNull();
  });

  it("removes the detail on close, sets nodetail and marks no row", async () => {
    render(<Inbox {...props([asking, other])} />);
    await userEvent.click(closeButton()!);
    expect(detail()).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(rows()).toHaveLength(2);
    expect(marked()).toHaveLength(0);
    expect(screen.queryByText("Postgres or SQLite?")).toBeNull();
  });

  it("brings the detail back with the picked row", async () => {
    render(<Inbox {...props([asking, other])} />);
    await userEvent.click(closeButton()!);
    await userEvent.click(rowFor("HUL-2"));
    expect(split().classList.contains("nodetail")).toBe(false);
    expect(detail()?.textContent).toContain("Which region?");
    expect(closeButton()).toBeTruthy();
    expect(marked().map((row) => row.textContent?.includes("HUL-2"))).toEqual([true]);
  });

  it("is still closed after leaving the screen and coming back", async () => {
    const first = render(<Inbox {...props([asking, other])} />);
    await userEvent.click(closeButton()!);
    first.unmount();
    render(<Inbox {...props([asking, other])} />);
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(detail()).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(marked()).toHaveLength(0);
  });

  it("puts the filed line in the list, as on the phone", async () => {
    calls.acceptProposals.mockResolvedValue([accepted]);
    render(<Inbox {...props([asking], [proposal])} />);
    await userEvent.click(rowFor("Retry a failed upload"));
    await userEvent.click(screen.getByRole("button", { name: "Accept" }));
    const line = await screen.findByText(/Filed in Backlog/);
    expect(screen.getByRole("region", { name: "Waiting for you" }).contains(line)).toBe(true);
    expect(detail()?.contains(line) ?? false).toBe(false);
  });
});
