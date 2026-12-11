/**
 * HUL-38, Done 2: a task filed from a proposal says where it came from. The
 * task panel shows who proposed it and from which task, and opens that task.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ISSUE_DETAIL_FIELDS, type Agent, type Artifact, type Issue, type Milestone, type Project } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn(), updateIssue: vi.fn(), moveIssue: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import IssueDetail from "./IssueDetail";

const issue = (over: Partial<Issue> = {}) =>
  ({
    id: "i1",
    key: "HUL-1",
    number: 1,
    projectId: "p1",
    projectPrefix: "HUL",
    milestoneId: null,
    title: "A task",
    body: "",
    status: "todo",
    priority: "medium",
    dueDate: null,
    assignee: null,
    attempt: 0,
    runCount: 0,
    mergeRevision: null,
    prUrl: null,
    prNumber: null,
    pinnedCommentId: null,
    blockedBy: null,
    projectName: "Hulahoop",
    moves: ["in_progress"],
    files: [],
    runs: [],
    reviews: [],
    comments: [],
    currentRun: null,
    ...over,
  }) as unknown as Issue;

const projects = [
  { id: "p1", name: "Hulahoop", prefix: "HUL" },
  { id: "p2", name: "Other", prefix: "OTH" },
] as unknown as Project[];
const milestones = [{ id: "m1", projectId: "p1", title: "0.1.0", status: "open" }] as unknown as Milestone[];

function setup(
  value: Issue = issue(),
  agents: Agent[] = [],
  onOpenLiveView?: (agentId: string) => void,
  milestoneList: Milestone[] = milestones,
  artifacts: Artifact[] = [],
) {
  const onChanged = vi.fn();
  const onClose = vi.fn();
  const onSaved = vi.fn();
  const onOpen = vi.fn();
  const onOpenArtifact = vi.fn();
  render(
    <IssueDetail
      issue={value}
      draft={{}}
      onDraft={() => {}}
      workspaceId="w1"
      agents={agents}
      projects={projects}
      milestones={milestoneList}
      columns={[]}
      artifacts={artifacts}
      onOpenArtifact={onOpenArtifact}
      onChanged={onChanged}
      onOpenTranscript={() => {}}
      onSaved={onSaved}
      onError={() => {}}
      issues={[]}
      onOpen={onOpen}
      {...(onOpenLiveView ? { onOpenLiveView } : {})}
    />,
  );
  return { onChanged, onClose, onSaved, onOpen, onOpenArtifact };
}

beforeEach(() => {
  api.gql.mockReset().mockResolvedValue({});
  api.updateIssue.mockReset().mockResolvedValue(undefined);
  api.moveIssue.mockReset().mockResolvedValue(undefined);
});

const origin = {
  proposedBy: "Reviewer",
  reason: "Seen in the log, outside this task",
  fromTask: { id: "t9", key: "HUL-9", title: "Checkout page" },
};

describe("a task filed from a proposal", () => {
  it("is read with the detail query", () => {
    expect(ISSUE_DETAIL_FIELDS).toMatch(/proposedFrom\s*\{[^}]*proposedBy[^}]*reason[^}]*fromTask\s*\{\s*id\s+key\s+title\s*\}/);
  });

  it("says who proposed it and from which task", () => {
    setup(issue({ parent: null, subTasks: [], proposedFrom: origin } as never));
    expect(screen.getByText(/Proposed by Reviewer/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /HUL-9/ }).textContent).toMatch(/HUL-9/);
  });

  it("opens the task it came from", async () => {
    const { onOpen } = setup(issue({ parent: null, subTasks: [], proposedFrom: origin } as never));
    await userEvent.click(screen.getByRole("button", { name: /HUL-9/ }));
    expect(onOpen).toHaveBeenCalledWith("t9");
  });

  it("names no task when the one it came from is gone", () => {
    setup(issue({ parent: null, subTasks: [], proposedFrom: { ...origin, proposedBy: null, fromTask: null } } as never));
    expect(screen.getByText(/Proposed by an agent/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /HUL-9/ })).toBeNull();
  });

  it("an ordinary task has no such line", () => {
    setup(issue({ parent: null, subTasks: [], proposedFrom: null } as never));
    expect(screen.queryByText(/Proposed by/)).toBeNull();
  });
});
