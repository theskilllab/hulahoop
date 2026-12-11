// Contract (HUL-135 Done when 1 and 2): the Inbox lists a Lumi question as
// "Lumi asks" with the task's key, answers it in place, and drops the item
// once the reloaded task has no open question. Selection follows item ids.
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Comment, IssueSummary, WorkflowDoc } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn(), loadPullRequests: vi.fn(), loadRunnerCapacity: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
const lumi = vi.hoisted(() => ({ answerLumiQuestion: vi.fn() }));
vi.mock("../lumiApi", async (importOriginal) => ({ ...(await importOriginal<typeof import("../lumiApi")>()), ...lumi }));
vi.mock("../ws", () => ({
  useRunDiff: () => ({ patch: "", live: true, updatedAt: null, error: null, reconnecting: false }),
}));

import Inbox from "./Inbox";

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const QUESTION = "Should the export include archived tasks?";

const agentQuestion: Comment = {
  id: "c-q",
  author: "Architect",
  authorType: "agent",
  body: "Postgres or SQLite?",
  pinned: true,
  createdAt: minutesAgo(40),
};

const task = (number: number, over: Record<string, unknown> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status: "todo",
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
    moves: [],
    ...over,
  }) as unknown as IssueSummary;

const asked = task(4, { title: "Export tasks as CSV", lumiQuestion: { id: "c-lumi", body: QUESTION, createdAt: minutesAgo(15) } });
const blockedAndAsked = task(5, {
  title: "Pick a database",
  status: "blocked",
  pinnedCommentId: "c-q",
  pinnedComment: agentQuestion,
  blockedBy: agentQuestion.body,
  updatedAt: minutesAgo(40),
  lumiQuestion: { id: "c-lumi5", body: "Is SQLite enough?", createdAt: minutesAgo(20) },
});

const workflow = { source: "", updatedAt: null, errors: [], sections: [] } as unknown as WorkflowDoc;

function props(issues: IssueSummary[]) {
  return {
    issues,
    proposals: [],
    projects: [],
    workflow,
    onOpenTask: vi.fn(),
    onOpenSettings: vi.fn(),
    onChanged: vi.fn(),
    onProposalsChanged: vi.fn().mockResolvedValue(undefined),
  };
}

const rows = () => screen.queryAllByRole("button").filter((button) => button.hasAttribute("aria-current"));
const selectedRow = () => rows().find((row) => row.getAttribute("aria-current") === "true");

beforeEach(() => {
  api.gql.mockResolvedValue({});
  api.loadPullRequests.mockResolvedValue([]);
  api.loadRunnerCapacity.mockResolvedValue(null);
  lumi.answerLumiQuestion.mockReset().mockResolvedValue(undefined);
});

describe("Inbox: a Lumi question", () => {
  it("lists it as 'Lumi asks' with the task's key and shows the question", () => {
    render(<Inbox {...props([asked])} />);
    expect(rows()).toHaveLength(1);
    expect(rows()[0].textContent).toContain("HUL-4");
    expect(rows()[0].textContent).toContain("Lumi asks");
    expect(screen.getByRole("heading", { name: "Lumi asks · HUL-4" })).toBeTruthy();
    expect(screen.getByText(QUESTION)).toBeTruthy();
  });

  it("counts Lumi's questions with the questions in the subtitle", () => {
    render(<Inbox {...props([asked, blockedAndAsked])} />);
    expect(screen.getByText(/3 questions/)).toBeTruthy();
  });

  it("answers in place, then drops the item once the task has no open question", async () => {
    const handlers = props([asked]);
    const { rerender } = render(<Inbox {...handlers} />);
    await userEvent.type(screen.getByRole("textbox", { name: "Your answer" }), "Yes, all of them.");
    await userEvent.click(screen.getByRole("button", { name: "Answer" }));
    await waitFor(() => expect(handlers.onChanged).toHaveBeenCalled());
    expect(lumi.answerLumiQuestion).toHaveBeenCalledWith("t4", "Yes, all of them.");

    rerender(<Inbox {...handlers} issues={[{ ...asked, lumiQuestion: null } as unknown as IssueSummary]} />);
    await waitFor(() => expect(rows()).toHaveLength(0));
    expect(screen.getByText("Inbox zero")).toBeTruthy();
  });

  it("lists a task blocked on an agent and asked by Lumi twice, and selects each on its own", async () => {
    render(<Inbox {...props([blockedAndAsked])} />);
    expect(rows()).toHaveLength(2);
    expect(selectedRow()?.textContent).toContain("Question");
    expect(screen.getByText("Postgres or SQLite?")).toBeTruthy();

    await userEvent.click(rows()[1]);
    expect(rows().filter((row) => row.getAttribute("aria-current") === "true")).toHaveLength(1);
    expect(selectedRow()?.textContent).toContain("Lumi asks");
    expect(screen.getByText("Is SQLite enough?")).toBeTruthy();
  });

  it("keeps the agent's question selected and listed after Lumi's is answered", async () => {
    const handlers = props([blockedAndAsked]);
    const { rerender } = render(<Inbox {...handlers} />);
    await userEvent.click(rows()[1]);
    rerender(<Inbox {...handlers} issues={[{ ...blockedAndAsked, lumiQuestion: null } as unknown as IssueSummary]} />);
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(selectedRow()?.textContent).toContain("Question");
    expect(screen.getByText("Postgres or SQLite?")).toBeTruthy();
  });
});
