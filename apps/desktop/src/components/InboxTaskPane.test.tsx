import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Comment, IssueSummary, Project, Repo } from "../api";
import type { InboxItem } from "../inbox";
import type { ToolFolder } from "../toolFolders";

const folders = vi.hoisted(() => ({
  addToolFolder: vi.fn(),
  decideToolFolder: vi.fn(),
  removeToolFolder: vi.fn(),
}));

vi.mock("../toolFolders", () => folders);

const api = vi.hoisted(() => ({ gql: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import InboxTaskPane from "./InboxTaskPane";

const question: Comment = {
  id: "c-q",
  author: "Developer",
  authorType: "agent",
  body: "The setup command needs /opt/go. May the runs read it?",
  pinned: true,
  createdAt: "2026-12-07T12:00:00Z",
};

const asking = {
  id: "t12",
  key: "HUL-12",
  number: 12,
  title: "Build the go tool",
  status: "blocked",
  priority: "medium",
  projectId: "p1",
  pinnedCommentId: "c-q",
  pinnedComment: question,
  blockedBy: question.body,
  moves: [],
} as unknown as IssueSummary;

function folder(change: Partial<ToolFolder>): ToolFolder {
  return {
    id: "f1",
    path: "/opt/go",
    onPath: ["bin"],
    why: "the setup command runs go",
    state: "pending",
    askedBy: "Developer",
    issueKey: "HUL-12",
    decidedBy: null,
    createdAt: "2026-12-07T12:00:00Z",
    decidedAt: null,
    ...change,
  };
}

function projectWith(toolFolders: ToolFolder[]): Project {
  const repo = {
    id: "r1",
    name: "api",
    remoteUrl: "https://github.com/acme/api.git",
    vcs: "jj",
    baseBookmark: "main",
    contractVersion: "1",
    fetchedAt: null,
    description: null,
    toolFolders,
  } as unknown as Repo;
  return { id: "p1", name: "Billing", prefix: "HUL", color: "#2f7ad8", repos: [repo] } as Project;
}

function show(item: InboxItem, projects: Project[]) {
  render(
    <InboxTaskPane
      item={item}
      projects={projects}
      titleOf={(status) => status}
      onOpenTask={vi.fn()}
      onChanged={vi.fn()}
      onError={vi.fn()}
    />,
  );
}

const item = (kind: InboxItem["kind"], issue: IssueSummary = asking): InboxItem => ({
  id: issue.id,
  issue,
  kind,
  raisedBy: "Developer",
  since: "2026-12-07T12:00:00Z",
  reason: null,
});

beforeEach(() => {
  for (const mutation of Object.values(folders)) mutation.mockReset();
  api.gql.mockReset().mockResolvedValue({ issue: { id: "t12", splitProposal: null } });
});

describe("InboxTaskPane tool folders (R9)", () => {
  it("lets a person approve the folder the blocked task asked for", async () => {
    folders.decideToolFolder.mockResolvedValue([folder({ state: "approved" })]);
    show(item("question"), [projectWith([folder({})])]);
    expect(screen.getByText("Tool folders")).toBeTruthy();
    expect(screen.getByText("/opt/go")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: /approve/i }));
    expect(folders.decideToolFolder).toHaveBeenCalledWith("f1", true);
  });

  it("lets a person refuse it", async () => {
    folders.decideToolFolder.mockResolvedValue([folder({ state: "refused" })]);
    show(item("question"), [projectWith([folder({})])]);
    await userEvent.click(screen.getByRole("button", { name: /refuse/i }));
    expect(folders.decideToolFolder).toHaveBeenCalledWith("f1", false);
  });

  it("shows them on a stopped task that asked for a folder too", () => {
    show(item("stopped"), [projectWith([folder({})])]);
    expect(screen.getByRole("button", { name: /approve/i })).toBeTruthy();
  });

  it("shows nothing for a task whose folder another task asked for", () => {
    show(item("question"), [projectWith([folder({ issueKey: "HUL-99" })])]);
    expect(screen.queryByText("Tool folders")).toBeNull();
    expect(screen.queryByRole("button", { name: /approve/i })).toBeNull();
  });

  it("shows nothing once the task's folder is decided", () => {
    show(item("question"), [projectWith([folder({ state: "approved" })])]);
    expect(screen.queryByText("Tool folders")).toBeNull();
  });

  it("shows nothing on a task in review", () => {
    show(item("review", { ...asking, status: "in_review" } as IssueSummary), [projectWith([folder({})])]);
    expect(screen.queryByText("Tool folders")).toBeNull();
  });
});

// Done when 5: the Inbox shows a proposed split as the same card, and Accept decides it.
describe("InboxTaskPane with a proposed split", () => {
  const split = {
    id: "sp1",
    reason: "The column and its docs ship apart.",
    proposedBy: "Architect",
    createdAt: "2026-12-08T10:00:00Z",
    subTasks: [
      { position: 1, title: "Add the column", plan: "Add it.", repository: null, after: [] },
      { position: 2, title: "Document the column", plan: "Say so.", repository: null, after: [] },
    ],
    keeps: [],
    replaces: [],
    askedAgain: false,
    readsAnswers: false,
  };

  it("shows the sub-tasks with Accept split and Reject, and Accept sends acceptSplit", async () => {
    api.gql.mockImplementation(async (query: string) => {
      if (query.includes("splitProposal")) return { issue: { id: "t12", splitProposal: split } };
      return { acceptSplit: { id: "t12", status: "in_progress" } };
    });
    show(item("question"), [projectWith([])]);
    const accept = await screen.findByRole("button", { name: "Accept split" });
    expect(screen.getByRole("button", { name: "Reject" })).toBeTruthy();
    expect(screen.getByText(/Add the column/)).toBeTruthy();
    expect(screen.getByText(/Document the column/)).toBeTruthy();
    await userEvent.click(accept);
    const accepted = api.gql.mock.calls.filter(([query]) => String(query).includes("acceptSplit"));
    expect(accepted.length).toBe(1);
    expect(Object.values(accepted[0][1] as Record<string, unknown>)).toContain("t12");
  });
});
