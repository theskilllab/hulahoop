import { beforeEach, describe, expect, it, vi } from "vitest";

// A release's task rows show each task's status icon and pull request number,
// so both requests that carry tasks ask the issue for them. The server is
// stood in for at `gql`.

const gql = vi.hoisted(() => vi.fn());

vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), gql }));

import { previewRelease, release } from "./releaseApi";

const issues = [
  { id: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: 41 },
  { id: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];

const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: 41 },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
];

const ISSUE_FIELDS = /issue\s*\{\s*id\s+key\s+title\s+status\s+prNumber\s*\}/;

beforeEach(() => gql.mockReset());

describe("a release's tasks", () => {
  it("are asked with their status and pull request number in the preview, and mapped", async () => {
    gql.mockResolvedValue({
      repo: {
        baseBookmark: "main",
        releasePreview: {
          suggestedVersion: "v1.2.4",
          notes: "Notes.",
          notesWriting: { state: "NONE", written: false, reason: null, taskCount: 0 },
          tasks: issues.map((issue) => ({ issue })),
        },
      },
    });
    const preview = await previewRelease("repo-a", null, []);
    expect(gql.mock.calls[0][0]).toMatch(ISSUE_FIELDS);
    expect(preview.tasks).toEqual(tasks);
  });

  it("are asked with their status and pull request number on a saved release, and mapped", async () => {
    gql.mockResolvedValue({
      release: {
        id: "r1",
        milestoneId: "m1",
        repo: { id: "repo-a", name: "app" },
        version: "v1.3.0",
        name: null,
        status: "DRAFT",
        prerelease: false,
        publishedAt: null,
        updatedAt: "2026-03-01T12:00:00Z",
        target: "main",
        targetCommit: "0123456789abcdef",
        notes: "Notes.",
        notesEdited: false,
        notesWriting: { state: "NONE", written: false, reason: null, taskCount: 0 },
        githubUrl: null,
        publishError: null,
        tasks: issues.map((issue) => ({ leftOut: issue.id === "i4", issue })),
      },
    });
    const saved = await release("r1");
    expect(gql.mock.calls[0][0]).toMatch(ISSUE_FIELDS);
    expect(saved.tasks).toEqual(tasks);
    expect(saved.leftOut).toEqual(["i4"]);
  });
});
