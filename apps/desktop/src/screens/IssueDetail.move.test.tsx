import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn(), updateIssue: vi.fn(), moveIssue: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import IssueDetail from "./IssueDetail";

const REFUSAL = "Pull request #7 is still open on GitHub. Merge it there, or from Pull requests here, then move HUL-1 to Done again.";

const inReview = {
  id: "i1",
  key: "HUL-1",
  number: 1,
  projectId: null,
  milestoneId: null,
  title: "A task",
  body: "",
  status: "in_review",
  priority: "medium",
  dueDate: null,
  assignee: null,
  attempt: 0,
  runCount: 0,
  mergeRevision: null,
  prUrl: null,
  prNumber: 7,
  pinnedCommentId: null,
  blockedBy: null,
  moves: ["done"],
  files: [],
  runs: [],
  reviews: [],
  comments: [],
  currentRun: null,
} as unknown as Issue;

beforeEach(() => {
  api.gql.mockReset().mockResolvedValue({});
  api.updateIssue.mockReset().mockResolvedValue(undefined);
  api.moveIssue.mockReset().mockRejectedValue(new Error(REFUSAL));
});

describe("The status menu, when the server refuses a move to Done", () => {
  it("shows the server's reason and keeps the old status", async () => {
    const onError = vi.fn();
    const onSaved = vi.fn();
    render(
      <IssueDetail
        issue={inReview}
        draft={{}}
        onDraft={() => {}}
        workspaceId="w1"
        agents={[]}
        projects={[]}
        milestones={[]}
        columns={[]}
        artifacts={[]}
        onOpenArtifact={() => {}}
        onChanged={vi.fn()}
        onOpenTranscript={() => {}}
        onSaved={onSaved}
        onError={onError}
        issues={[]}
        onOpen={() => {}}
      />,
    );

    await userEvent.click(screen.getByRole("button", { name: "Status" }));
    await userEvent.click(screen.getByRole("option", { name: /done/i }));

    expect(api.moveIssue).toHaveBeenCalledWith("i1", "done");
    await waitFor(() => expect(onError).toHaveBeenCalledWith(REFUSAL));
    expect(onSaved).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Status" }).textContent).toMatch(/in review/i);
  });
});
