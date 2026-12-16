import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { addComment, gql, type Comment, type Issue } from "../api";

vi.mock("../api", () => ({ addComment: vi.fn(), gql: vi.fn(), loadRunnerCapacity: vi.fn(async () => null) }));

import Activity from "./Activity";

const NOTICE = "This task is Blocked, so no agent will act on a comment.";
const RESUMABLE = `${NOTICE} Comment and resume sends it and starts the agent Resume would start.`;
const ASKED = `${NOTICE} Answer the question above to resume it.`;
const DRAFT = "Keep the old column names.";

const pinned = (authorType: string, body: string) =>
  ({
    id: "c1",
    author: authorType === "agent" ? "Developer" : "Hulahoop",
    authorType,
    body,
    pinned: true,
    createdAt: "2026-01-01T00:00:00Z",
    runId: null,
    mentions: [],
  }) as unknown as Comment;

const task = (over: Partial<Issue> = {}) =>
  ({ id: "i1", status: "in_progress", runs: [], comments: [], pinnedCommentId: null, blockedBy: null, ...over }) as unknown as Issue;

/** Blocked after the Developer's run failed: the server's note is pinned and Resume is offered. */
const failed = () =>
  task({ status: "blocked", comments: [pinned("server", "Developer's run failed: boom.")], pinnedCommentId: "c1", resumeOffered: true } as Partial<Issue>);

/** Blocked on the Developer's question: only an answer resumes it. */
const asked = () =>
  task({ status: "blocked", comments: [pinned("agent", "Which date format?")], pinnedCommentId: "c1", resumeOffered: false } as Partial<Issue>);

function show(issue: Issue, { draft = "", onDraft = vi.fn(), onError = vi.fn(), onChanged = vi.fn() } = {}) {
  render(
    <Activity issue={issue} agents={[]} draft={draft} onDraft={onDraft} onOpenTranscript={vi.fn()} onOpenTask={vi.fn()} onChanged={onChanged} onError={onError} />,
  );
}

const notice = () => screen.queryAllByRole("note").find((node) => node.textContent?.startsWith(NOTICE)) ?? null;
const secondAction = () => screen.queryByRole("button", { name: "Comment and resume" });
const sentWith = (name: string) => vi.mocked(gql).mock.calls.filter(([query]) => query.includes(name));

beforeEach(() => {
  cleanup();
  vi.mocked(gql).mockReset();
  vi.mocked(gql).mockResolvedValue({});
  vi.mocked(addComment).mockReset();
  vi.mocked(addComment).mockResolvedValue(undefined);
});

describe("the comment box of a Blocked task", () => {
  it("says no agent acts on a comment and offers Comment and resume where Resume is offered", () => {
    show(failed());
    expect(notice()?.textContent).toBe(RESUMABLE);
    expect(secondAction()).toBeTruthy();
    expect(screen.getByRole("button", { name: "Comment" })).toBeTruthy();
  });

  it("shows the notice only on a task blocked on an agent's question", () => {
    show(asked());
    expect(notice()?.textContent).toBe(ASKED);
    expect(secondAction()).toBeNull();
    expect(screen.getByRole("button", { name: "Comment" })).toBeTruthy();
  });

  it("shows neither on a task that is not Blocked", () => {
    show(task({ resumeOffered: false } as Partial<Issue>));
    expect(notice()).toBeNull();
    expect(secondAction()).toBeNull();
    expect(screen.getByRole("button", { name: "Comment" })).toBeTruthy();
  });

  it("disables both actions together while there is nothing to send", () => {
    show(failed());
    expect((secondAction() as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Comment" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("sending from the comment box of a Blocked task", () => {
  it("Comment and resume sends commentAndResume, clears the draft and shows a returned note as the error", async () => {
    const note = "the comment was kept, but the task could not be resumed: the run limit is reached";
    vi.mocked(gql).mockImplementation(async (query: string) =>
      (query.includes("commentAndResume") ? { commentAndResume: { comment: { id: "c2" }, resumed: false, note } } : {}) as never,
    );
    const onDraft = vi.fn();
    const onError = vi.fn();
    const onChanged = vi.fn();
    show(failed(), { draft: DRAFT, onDraft, onError, onChanged });

    fireEvent.click(secondAction() as HTMLElement);

    await vi.waitFor(() => expect(onError).toHaveBeenCalledWith(note));
    expect(sentWith("commentAndResume").map(([, variables]) => variables)).toEqual([{ id: "i1", body: DRAFT }]);
    expect(addComment).not.toHaveBeenCalled();
    expect(onChanged).toHaveBeenCalled();
    const cleared = onDraft.mock.calls.map(([update]) => update(DRAFT));
    expect(cleared).toContain("");
  });

  it("Comment and resume that resumed shows no error", async () => {
    vi.mocked(gql).mockImplementation(async (query: string) =>
      (query.includes("commentAndResume") ? { commentAndResume: { comment: { id: "c2" }, resumed: true, note: null } } : {}) as never,
    );
    const onError = vi.fn();
    const onChanged = vi.fn();
    show(failed(), { draft: DRAFT, onError, onChanged });

    fireEvent.click(secondAction() as HTMLElement);

    await vi.waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(sentWith("commentAndResume")).toHaveLength(1);
    expect(onError).not.toHaveBeenCalled();
  });

  it("Comment stays the ordinary send", async () => {
    const onChanged = vi.fn();
    show(failed(), { draft: DRAFT, onChanged });

    fireEvent.click(screen.getByRole("button", { name: "Comment" }));

    await vi.waitFor(() => expect(addComment).toHaveBeenCalledWith("i1", DRAFT));
    expect(sentWith("commentAndResume")).toHaveLength(0);
  });
});
