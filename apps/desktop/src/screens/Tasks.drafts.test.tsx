import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  IssueGoneError,
  loadIssueDetail,
  type Issue,
  type IssueSummary,
} from "../api";
import { announce } from "../changes";
import type { DraftUpdate, TaskDraft } from "./IssueDetail";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
  loadIssueDetail: vi.fn(),
}));

// The real editors are lazy TipTap and cannot be typed into in jsdom, so the
// panel's body is a stand-in that shows and writes the comment draft.
// `useIssueDetail` stays real: it is what learns that a task is gone.
vi.mock("./IssueDetail", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./IssueDetail")>()),
  default: ({ draft, onDraft }: { draft: TaskDraft; onDraft: DraftUpdate }) => (
    <div>
      <span data-testid="comment-draft">{draft.comment ?? ""}</span>
      <button type="button" onClick={() => onDraft("comment", () => "hello")}>
        Type hello
      </button>
    </div>
  ),
}));

import Tasks from "./Tasks";

const GONE = "This task no longer exists.";

const summary = (key: string): IssueSummary =>
  ({
    id: key,
    key,
    title: `Title ${key}`,
    status: "todo",
    priority: "medium",
    projectId: null,
    labels: [],
  }) as unknown as IssueSummary;

const detail = (key: string) =>
  ({ id: key, key, title: `Title ${key}`, runs: [] }) as unknown as Issue;

/** What `issue(id)` answers per task id: the task, null (gone), or a failure. */
let answers: Record<string, "task" | "gone" | "fail">;

// `loadIssueDetail` calls `gql` inside its own module, out of a mock's reach,
// so the load itself is stood in for, failing the way the real one does.
function mockServer() {
  vi.mocked(loadIssueDetail).mockImplementation(async (id: string) => {
    const answer = answers[id] ?? "task";
    if (answer === "fail") throw new Error("connection dropped");
    if (answer === "gone") throw new IssueGoneError(GONE);
    return detail(id);
  });
}

function tasks(openId: string) {
  return (
    <Tasks
      workspaceId="w1"
      issues={[summary("HUL-1"), summary("HUL-2")]}
      projects={[]}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onNewArtifact={() => {}}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={openId}
      onOpen={() => {}}
      onNew={() => {}}
      onChanged={() => {}}
    />
  );
}

/** Tells the open task's hook that its row changed, so it loads again. */
async function reloadIssues() {
  await act(async () => {
    announce({
      tables: ["issues"],
      issueIds: [],
      runIds: [],
      reloadAll: false,
    });
  });
}

/** Opens HUL-1 and types "hello" into its comment draft. */
async function openWithDraft() {
  const view = render(tasks("HUL-1"));
  await userEvent.click(
    await screen.findByRole("button", { name: "Type hello" }),
  );
  expect(screen.getByTestId("comment-draft").textContent).toBe("hello");
  return view;
}

beforeEach(() => {
  localStorage.clear();
  answers = {};
  mockServer();
});

describe("Tasks drafts of a deleted task", () => {
  it("forgets the draft when the open task turns out to be gone", async () => {
    await openWithDraft();

    answers["HUL-1"] = "gone";
    await reloadIssues();
    expect(await screen.findByText(GONE)).toBeTruthy();
    expect(screen.queryByTestId("comment-draft")).toBeNull();

    answers["HUL-1"] = "task";
    await reloadIssues();
    expect((await screen.findByTestId("comment-draft")).textContent).toBe("");
  });

  it("keeps the draft when the load fails for another reason", async () => {
    await openWithDraft();

    answers["HUL-1"] = "fail";
    await reloadIssues();
    answers["HUL-1"] = "task";
    await reloadIssues();
    expect((await screen.findByTestId("comment-draft")).textContent).toBe(
      "hello",
    );
  });

  it("does not drop another task's draft when a different task is gone", async () => {
    const { rerender } = await openWithDraft();

    answers["HUL-2"] = "gone";
    rerender(tasks("HUL-2"));
    expect(await screen.findByText(GONE)).toBeTruthy();

    rerender(tasks("HUL-1"));
    expect((await screen.findByTestId("comment-draft")).textContent).toBe(
      "hello",
    );
  });
});
