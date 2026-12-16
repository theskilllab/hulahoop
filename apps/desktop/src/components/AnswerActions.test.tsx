import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Comment, type Issue } from "../api";

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), gql: vi.fn() }));

import { BlockedQuestion } from "./Activity";

/** The Developer's pinned question. Invented text. */
const question = {
  id: "q1",
  author: "Developer",
  authorType: "agent",
  body: "Should the importer keep rows with no date?",
  pinned: true,
  createdAt: "2026-12-16T10:00:00Z",
  runId: "r1",
  mentions: [],
} as unknown as Comment;

const blocked = (sendOn: { asker: string; nextAgent: string | null; status: string } | null) =>
  ({ id: "i1", status: "blocked", blockedBy: null, sendOn }) as unknown as Issue;

const hint = (where: string) =>
  `Answer without a turn when nothing is left to do: Developer does not run, the answer stays on the task for the next agent to read, and the task goes on to ${where}.`;

/** The paragraph whose whole text is `text`, however it is marked up inside. */
const paragraph = (text: string) =>
  screen.queryByText((_, element) => element?.tagName === "P" && element.textContent === text);

const calls = (field: string) => vi.mocked(gql).mock.calls.filter(([query]) => query.includes(field));

function show(sendOn: Parameters<typeof blocked>[0]) {
  const onChanged = vi.fn();
  render(<BlockedQuestion issue={blocked(sendOn)} question={question} onChanged={onChanged} onError={() => {}} />);
  return { onChanged };
}

beforeEach(() => {
  cleanup();
  vi.mocked(gql).mockReset();
  vi.mocked(gql).mockResolvedValue({});
});

describe("answering without a turn", () => {
  it("offers it, naming the next agent, when the task can be sent on", () => {
    show({ asker: "Developer", nextAgent: "Reviewer", status: "In review" });
    expect(paragraph(hint("Reviewer"))).not.toBeNull();
    expect(screen.getByRole("button", { name: "Answer without a turn" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Answer and resume" })).toBeTruthy();
  });

  it("names the status when no agent starts", () => {
    show({ asker: "Developer", nextAgent: null, status: "In review" });
    expect(paragraph(hint("In review"))).not.toBeNull();
  });

  it("is not offered when the task cannot be sent on", () => {
    show(null);
    expect(screen.queryByText(/Answer without a turn when/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Answer without a turn" })).toBeNull();
    expect(screen.getByRole("button", { name: "Answer and resume" })).toBeTruthy();
  });

  it("needs words before either button works", () => {
    show({ asker: "Developer", nextAgent: "Reviewer", status: "In review" });
    const without = screen.getByRole("button", { name: "Answer without a turn" }) as HTMLButtonElement;
    const resume = screen.getByRole("button", { name: "Answer and resume" }) as HTMLButtonElement;
    expect(without.disabled).toBe(true);
    expect(resume.disabled).toBe(true);
    fireEvent.change(screen.getByRole("textbox", { name: "Your answer" }), { target: { value: "Keep them." } });
    expect(without.disabled).toBe(false);
    expect(resume.disabled).toBe(false);
  });

  it("sends the trimmed answer on with sendOnIssue, not resumeIssue", async () => {
    const { onChanged } = show({ asker: "Developer", nextAgent: "Reviewer", status: "In review" });
    fireEvent.change(screen.getByRole("textbox", { name: "Your answer" }), { target: { value: "  Keep them.  " } });
    fireEvent.click(screen.getByRole("button", { name: "Answer without a turn" }));
    await vi.waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(calls("sendOnIssue").map(([, variables]) => variables)).toEqual([{ id: "i1", answer: "Keep them." }]);
    expect(calls("resumeIssue")).toEqual([]);
  });

  it("keeps ⌘↵ for the ordinary answer", async () => {
    const { onChanged } = show({ asker: "Developer", nextAgent: "Reviewer", status: "In review" });
    const box = screen.getByRole("textbox", { name: "Your answer" });
    fireEvent.change(box, { target: { value: "Keep them." } });
    fireEvent.keyDown(box, { key: "Enter", metaKey: true });
    await vi.waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(calls("resumeIssue").map(([, variables]) => variables)).toEqual([{ id: "i1", answer: "Keep them." }]);
    expect(calls("sendOnIssue")).toEqual([]);
  });
});
