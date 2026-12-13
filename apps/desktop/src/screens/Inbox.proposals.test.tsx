/**
 * HUL-38 in the Inbox screen: open proposals are listed after the task items
 * with their reason, agent and source task; one opens in full; it is accepted
 * (Backlog, medium by default) or dismissed, alone or several at once.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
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

import Inbox from "./Inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const asking = {
  id: "t1",
  key: "HUL-1",
  number: 1,
  title: "Pick a database",
  status: "blocked",
  priority: "medium",
  projectId: "p1",
  milestoneId: null,
  dueDate: null,
  assignee: null,
  currentRun: null,
  blockedBy: "Postgres or SQLite?",
  pinnedCommentId: "c-q",
  pinnedComment: { id: "c-q", author: "Architect", authorType: "agent", body: "Postgres or SQLite?", pinned: true, createdAt: minutesAgo(40) },
  prNumber: null,
  prUrl: null,
  updatedAt: minutesAgo(5),
  moves: [],
} as unknown as IssueSummary;

const proposal = (n: number, over: Partial<TaskProposal> = {}): TaskProposal => ({
  id: `p${n}`,
  title: `Proposal ${n}`,
  body: `Do thing ${n}.`,
  reason: `Reason ${n}`,
  state: "open",
  createdAt: minutesAgo(60 - n),
  projectId: "p1",
  proposedBy: "Reviewer",
  fromTask: { id: "t9", key: "HUL-9", title: "Checkout page" },
  task: null,
  ...over,
});

const retry = proposal(1, {
  title: "Retry a failed upload",
  reason: "Seen in the log, outside this task",
  body: "The upload gives up on the first error.\n\nRetry three times, then say so on the task.",
  createdAt: minutesAgo(90),
});

const workflow = { source: "", updatedAt: null, errors: [], sections: [] } as unknown as WorkflowDoc;

function props(issues: IssueSummary[], proposals: TaskProposal[]) {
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
const selectedRow = () => rows().find((row) => row.getAttribute("aria-current") === "true");
const rowOf = (title: string) => rows().find((row) => row.textContent?.includes(title))!;
const box = (title: string) => screen.getByRole("checkbox", { name: `Select ${title}` });

const accepted = (id: string, n: number): ProposalOutcome => ({
  id,
  state: "accepted",
  error: null,
  task: { id: `new-${n}`, key: `HUL-${n}`, title: `Filed ${n}` },
});
const dismissed = (id: string): ProposalOutcome => ({ id, state: "dismissed", error: null, task: null });

beforeEach(() => {
  api.gql.mockResolvedValue({});
  api.loadPullRequests.mockResolvedValue([]);
  api.loadRunnerCapacity.mockResolvedValue(null);
  calls.acceptProposals.mockReset();
  calls.dismissProposals.mockReset();
});

// Done 1
describe("proposals in the Inbox list", () => {
  it("lists them after the task items, newest first, with title, reason, agent and source task", () => {
    render(<Inbox {...props([asking], [retry, proposal(2)])} />);
    const listed = rows();
    expect(listed).toHaveLength(3);
    expect(listed[0].textContent).toContain("HUL-1");
    expect(listed[1].textContent).toContain("Proposal 2");
    expect(listed[2].textContent).toContain("Retry a failed upload");
    const row = listed[2];
    expect(row.textContent).toContain("Seen in the log, outside this task");
    expect(row.textContent).toContain("Proposed");
    expect(row.textContent).toContain("Reviewer");
    expect(row.textContent).toContain("HUL-9");
    expect(row.textContent).toContain("2 h");
  });

  it("lists proposals when no task waits, instead of Inbox zero", () => {
    render(<Inbox {...props([], [retry])} />);
    expect(screen.queryByText("Inbox zero")).toBeNull();
    expect(rows()).toHaveLength(1);
    expect(selectedRow()?.textContent).toContain("Retry a failed upload");
  });

  it("counts them in the subtitle", () => {
    render(<Inbox {...props([asking], [retry, proposal(2)])} />);
    expect(screen.getByText(/· 2 proposed/)).toBeTruthy();
  });

  it("shows Inbox zero only when no task waits and nothing is proposed", () => {
    render(<Inbox {...props([], [])} />);
    expect(screen.getByText("Inbox zero")).toBeTruthy();
  });

  it("checking a row's box does not open it", async () => {
    render(<Inbox {...props([asking], [retry])} />);
    expect(selectedRow()?.textContent).toContain("HUL-1");
    await userEvent.click(box("Retry a failed upload"));
    expect((box("Retry a failed upload") as HTMLInputElement).checked).toBe(true);
    expect(selectedRow()?.textContent).toContain("HUL-1");
  });

  it("the Proposed filter hides the task items", async () => {
    render(<Inbox {...props([asking], [retry, proposal(2)])} />);
    const filter = screen.getByRole("group", { name: "Show" });
    await userEvent.click(within(filter).getByRole("button", { name: /Proposed · 2/ }));
    expect(rows().map((row) => row.textContent?.includes("HUL-1"))).toEqual([false, false]);
    await userEvent.click(within(filter).getByRole("button", { name: /All · 3/ }));
    expect(rows()).toHaveLength(3);
  });

  it("drops a proposal that is no longer open and opens the next", async () => {
    const handlers = props([], [retry, proposal(2)]);
    const { rerender } = render(<Inbox {...handlers} />);
    expect(selectedRow()?.textContent).toContain("Proposal 2");
    rerender(<Inbox {...handlers} proposals={[retry]} />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(selectedRow()?.textContent).toContain("Retry a failed upload");
  });

  it("keeps the Proposed filter's number when only proposals are open", () => {
    render(<Inbox {...props([], [retry, proposal(2), proposal(3)])} />);
    const filter = screen.getByRole("group", { name: "Show" });
    expect(within(filter).getByRole("button", { name: /Proposed · 3/ })).toBeTruthy();
    expect(screen.getByText(/· 3 proposed/)).toBeTruthy();
  });
});

describe("an open proposal", () => {
  it("shows what to do in full, why, and links to the task that raised it", async () => {
    const handlers = props([asking], [retry]);
    render(<Inbox {...handlers} />);
    await userEvent.click(rowOf("Retry a failed upload"));
    expect(screen.getByText("The upload gives up on the first error.")).toBeTruthy();
    expect(screen.getByText("Retry three times, then say so on the task.")).toBeTruthy();
    expect(screen.getAllByText(/Seen in the log, outside this task/).length).toBeGreaterThan(1);
    expect(screen.getByText(/Proposed by Reviewer/)).toBeTruthy();

    const link = screen
      .getAllByRole("button", { name: /HUL-9/ })
      .find((button) => !button.hasAttribute("aria-current"))!;
    await userEvent.click(link);
    expect(handlers.onOpenTask).toHaveBeenCalledWith("t9");
  });

  it("says an agent proposed it when the agent is gone, with no link when the task is gone", () => {
    render(<Inbox {...props([], [proposal(1, { proposedBy: null, fromTask: null })])} />);
    expect(screen.getByText(/Proposed by an agent/)).toBeTruthy();
    expect(screen.queryAllByRole("button", { name: /HUL-9/ })).toHaveLength(0);
  });

  // Done 2
  it("Accept files it at medium by default, refreshes, and links to the new task", async () => {
    calls.acceptProposals.mockResolvedValue([accepted("p1", 20)]);
    const handlers = props([], [retry]);
    render(<Inbox {...handlers} />);
    await userEvent.click(screen.getByRole("button", { name: "Accept" }));

    await waitFor(() => expect(calls.acceptProposals).toHaveBeenCalledWith(["p1"], "medium"));
    await waitFor(() => expect(handlers.onProposalsChanged).toHaveBeenCalled());
    expect(handlers.onChanged).toHaveBeenCalled();
    expect(await screen.findByText(/Filed in Backlog/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: /HUL-20/ }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith("new-20");
  });

  // Done 3
  it("Dismiss sends its id and refreshes the list", async () => {
    calls.dismissProposals.mockResolvedValue([dismissed("p1")]);
    const handlers = props([], [retry]);
    render(<Inbox {...handlers} />);
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));

    await waitFor(() => expect(calls.dismissProposals).toHaveBeenCalledWith(["p1"]));
    await waitFor(() => expect(handlers.onProposalsChanged).toHaveBeenCalled());
    expect(calls.acceptProposals).not.toHaveBeenCalled();
  });
});

// Done 4
describe("several at once", () => {
  const three = [retry, proposal(2), proposal(3)];

  it("Dismiss 3 sends all three ids in one call", async () => {
    calls.dismissProposals.mockResolvedValue(three.map((p) => dismissed(p.id)));
    const handlers = props([asking], three);
    render(<Inbox {...handlers} />);
    for (const p of three) await userEvent.click(box(p.title));
    expect(screen.getByText(/3 selected/)).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Dismiss 3" }));

    await waitFor(() => expect(calls.dismissProposals).toHaveBeenCalledTimes(1));
    expect(calls.dismissProposals).toHaveBeenCalledWith(["p1", "p2", "p3"]);
    await waitFor(() => expect(handlers.onProposalsChanged).toHaveBeenCalled());
  });

  it("Accept 3 sends all three ids in one call at medium", async () => {
    calls.acceptProposals.mockResolvedValue(three.map((p, i) => accepted(p.id, 20 + i)));
    const handlers = props([asking], three);
    render(<Inbox {...handlers} />);
    for (const p of three) await userEvent.click(box(p.title));
    await userEvent.click(screen.getByRole("button", { name: "Accept 3" }));

    await waitFor(() => expect(calls.acceptProposals).toHaveBeenCalledTimes(1));
    expect(calls.acceptProposals).toHaveBeenCalledWith(["p1", "p2", "p3"], "medium");
    expect(await screen.findByText(/Filed in Backlog/)).toBeTruthy();
    for (const key of ["HUL-20", "HUL-21", "HUL-22"]) {
      expect(screen.getByRole("button", { name: new RegExp(key) })).toBeTruthy();
    }
  });

  it("Select all under the Proposed filter checks every listed proposal", async () => {
    calls.dismissProposals.mockResolvedValue(three.map((p) => dismissed(p.id)));
    render(<Inbox {...props([asking], three)} />);
    await userEvent.click(within(screen.getByRole("group", { name: "Show" })).getByRole("button", { name: /Proposed/ }));
    await userEvent.click(screen.getByRole("checkbox", { name: /Select all/ }));
    await userEvent.click(screen.getByRole("button", { name: "Dismiss 3" }));
    await waitFor(() => expect(calls.dismissProposals).toHaveBeenCalledWith(["p1", "p2", "p3"]));
  });

  it("says how many could not be decided, and why", async () => {
    calls.acceptProposals.mockResolvedValue([
      accepted("p1", 20),
      { id: "p2", state: "accepted", error: "that proposal was already accepted", task: null },
    ]);
    render(<Inbox {...props([], three.slice(0, 2))} />);
    await userEvent.click(box("Retry a failed upload"));
    await userEvent.click(box("Proposal 2"));
    await userEvent.click(screen.getByRole("button", { name: "Accept 2" }));
    expect(await screen.findByText(/1 of 2 could not be accepted: that proposal was already accepted/)).toBeTruthy();
  });
});
