import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue, Milestone, Project } from "../api";
import { takeRequest } from "../releaseOpen";

const api = vi.hoisted(() => ({ gql: vi.fn(), updateIssue: vi.fn(), moveIssue: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

const releases = vi.hoisted(() => ({ issueRelease: vi.fn(), milestoneReleases: vi.fn() }));
vi.mock("../releaseApi", async (importOriginal) => ({ ...(await importOriginal<typeof import("../releaseApi")>()), ...releases }));

import IssueDetail from "./IssueDetail";

const issue = (over: Partial<Issue> = {}) =>
  ({
    id: "i1",
    key: "EX-3",
    number: 3,
    projectId: "p1",
    projectPrefix: "EX",
    milestoneId: null,
    title: "Sort the inbox by age",
    body: "",
    status: "done",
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
    projectName: "Example",
    moves: [],
    files: [],
    runs: [],
    reviews: [],
    comments: [],
    currentRun: null,
    ...over,
  }) as unknown as Issue;

const projects = [{ id: "p1", name: "Example", prefix: "EX", repos: [] }] as unknown as Project[];
const milestones = [] as Milestone[];

function setup(value: Issue) {
  const onOpenRelease = vi.fn();
  render(
    <IssueDetail
      issue={value}
      draft={{}}
      onDraft={() => {}}
      workspaceId="w1"
      agents={[]}
      projects={projects}
      milestones={milestones}
      columns={[]}
      artifacts={[]}
      onOpenArtifact={() => {}}
      onChanged={() => {}}
      onOpenTranscript={() => {}}
      onSaved={() => {}}
      onError={() => {}}
      issues={[]}
      onOpen={() => {}}
      onOpenRelease={onOpenRelease}
    />,
  );
  return { onOpenRelease };
}

beforeEach(() => {
  api.gql.mockReset().mockResolvedValue({});
  releases.issueRelease.mockReset();
  takeRequest();
});

describe("IssueDetail, Released in", () => {
  it("links a done task's release and opens it on the milestones page", async () => {
    releases.issueRelease.mockResolvedValue({ kind: "released", version: "v1.2.0", releaseId: "r1", milestoneId: "m1" });
    const { onOpenRelease } = setup(issue());
    const link = await screen.findByRole("button", { name: "v1.2.0" });
    expect(releases.issueRelease).toHaveBeenCalledWith("i1");
    expect(screen.getByText("Released in").tagName).toBe("DT");
    await userEvent.click(link);
    expect(onOpenRelease).toHaveBeenCalled();
    expect(takeRequest()).toEqual({ milestoneId: "m1", releaseId: "r1" });
  });

  it("shows the version as plain text when Hulahoop does not have the release", async () => {
    releases.issueRelease.mockResolvedValue({ kind: "released", version: "v1.1.0", releaseId: null, milestoneId: null });
    setup(issue());
    expect(await screen.findByText("v1.1.0")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "v1.1.0" })).toBeNull();
  });

  it("says Unreleased for a done task not in a release yet", async () => {
    releases.issueRelease.mockResolvedValue({ kind: "unreleased" });
    setup(issue());
    expect((await screen.findByText("Unreleased")).classList.contains("dim")).toBe(true);
  });

  it("does not ask, and shows nothing, for a task that is not done", async () => {
    releases.issueRelease.mockResolvedValue({ kind: "unreleased" });
    setup(issue({ status: "in_progress" }));
    await waitFor(() => expect(screen.getByText("Pull request")).toBeTruthy());
    expect(releases.issueRelease).not.toHaveBeenCalled();
    expect(screen.queryByText("Released in")).toBeNull();
  });
});
