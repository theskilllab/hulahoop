import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Comment, type Issue } from "../api";

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), gql: vi.fn() }));

import { BlockedQuestion } from "./Activity";

/** A proposed split as `Issue.splitProposal` returns it. Invented text and keys. */
const proposal = (over: Record<string, unknown> = {}) => ({
  id: "sp1",
  reason: "The column and its docs ship apart.",
  proposedBy: "Architect",
  createdAt: "2026-12-08T10:00:00Z",
  subTasks: [
    { position: 1, title: "Add the column", plan: "## Column\n\nAdd it.", repository: "api", after: [] },
    { position: 2, title: "Document the column", plan: "## Docs\n\nSay so.", repository: "docs", after: ["1", "EX-9"] },
  ],
  keeps: [],
  replaces: ["EX-5"],
  askedAgain: false,
  readsAnswers: true,
  ...over,
});

/** Answers each query by what it names; `split` is what `splitProposal` returns, or an Error to throw. */
function serve(split: unknown) {
  vi.mocked(gql).mockImplementation(async (query: string) => {
    if (query.includes("splitProposal")) {
      if (split instanceof Error) throw split;
      return { issue: { id: "i1", splitProposal: split } };
    }
    if (query.includes("acceptSplit")) return { acceptSplit: { id: "i1", status: "in_progress" } };
    if (query.includes("rejectSplit")) return { rejectSplit: { id: "i1", status: "todo" } };
    return {};
  });
}

/** The variables of every gql call whose query names `field`. */
function sent(field: string): Record<string, unknown>[] {
  return vi
    .mocked(gql)
    .mock.calls.filter(([query]) => query.includes(field))
    .map(([, variables]) => (variables ?? {}) as Record<string, unknown>);
}

const question: Comment = {
  id: "q1",
  author: "Architect",
  authorType: "agent",
  body: "I propose splitting this task into 2 sub-tasks.\n\nYou can accept this split, reject it, or say what should change.",
  pinned: true,
  createdAt: "2026-12-08T10:00:00Z",
};
const blocked = { id: "i1", status: "blocked", blockedBy: null } as unknown as Issue;

function show(onChanged = vi.fn(), onError = vi.fn()) {
  render(<BlockedQuestion issue={blocked} question={question} onChanged={onChanged} onError={onError} />);
  return { onChanged, onError };
}

const card = () => screen.getByRole("region", { name: "Question from the agent" });

beforeEach(() => {
  cleanup();
  vi.mocked(gql).mockReset();
});

// Done when 5: the pinned split question is drawn as a card with the sub-tasks, the reason and both buttons.
describe("a proposed split on a blocked task", () => {
  it("shows the sub-tasks in order, the reason, and Accept split and Reject", async () => {
    serve(proposal());
    show();
    const accept = await screen.findByRole("button", { name: "Accept split" });
    expect(within(card()).getByRole("button", { name: "Reject" })).toBeTruthy();
    expect(accept).toBeTruthy();
    const items = within(card()).getAllByRole("listitem");
    expect(items[0].textContent).toContain("Add the column");
    expect(items[1].textContent).toContain("Document the column");
    expect(items[1].textContent).toContain("docs");
    expect(items[1].textContent).toContain("after 1, EX-9");
    expect(card().textContent).toContain("The column and its docs ship apart.");
    expect(card().textContent).toContain("EX-5");
    expect(sent("splitProposal")[0]).toBeTruthy();
  });

  it("keeps each plan behind a closed disclosure", async () => {
    serve(proposal());
    show();
    await screen.findByRole("button", { name: "Accept split" });
    const details = card().querySelectorAll("details");
    expect(details.length).toBe(2);
    for (const detail of details) expect(detail.open).toBe(false);
  });

  it("accepts with one click, never reading the words, then reloads the task", async () => {
    serve(proposal());
    const { onChanged } = show();
    await userEvent.click(await screen.findByRole("button", { name: "Accept split" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(Object.values(sent("acceptSplit")[0])).toContain("i1");
    expect(sent("resumeIssue")).toEqual([]);
  });

  it("rejects with the reason given, trimmed", async () => {
    serve(proposal());
    const { onChanged } = show();
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await userEvent.type(screen.getByRole("textbox", { name: "What should be different? (optional)" }), "  Do the docs first.  ");
    await userEvent.click(screen.getByRole("button", { name: "Reject split" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    const variables = sent("rejectSplit")[0];
    expect(Object.values(variables)).toContain("i1");
    expect(Object.values(variables)).toContain("Do the docs first.");
  });

  it("rejects with no reason as null", async () => {
    serve(proposal());
    show();
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await userEvent.click(screen.getByRole("button", { name: "Reject split" }));
    await waitFor(() => expect(sent("rejectSplit").length).toBe(1));
    expect(Object.values(sent("rejectSplit")[0])).toContain(null);
  });

  it("closes the reason box on Cancel without rejecting", async () => {
    serve(proposal());
    show();
    await userEvent.click(await screen.findByRole("button", { name: "Reject" }));
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "What should be different? (optional)" })).toBeNull();
    expect(sent("rejectSplit")).toEqual([]);
  });

  it("offers an answer in the person's own words when a decision model reads them", async () => {
    serve(proposal());
    show();
    const box = await screen.findByRole("textbox", { name: "Or answer in your own words" });
    await userEvent.type(box, " yes, go ahead ");
    await userEvent.click(within(card()).getByRole("button", { name: "Answer" }));
    await waitFor(() => expect(sent("resumeIssue").length).toBe(1));
    expect(Object.values(sent("resumeIssue")[0])).toContain("yes, go ahead");
  });

  // Done when 4: with no decision model the buttons still work, and no box suggests typing is read.
  it("has no own-words box when nothing reads typed answers, and the buttons stay", async () => {
    serve(proposal({ readsAnswers: false }));
    show();
    expect(await screen.findByRole("button", { name: "Accept split" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Reject" })).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Or answer in your own words" })).toBeNull();
    expect(screen.queryByRole("textbox", { name: "Your answer" })).toBeNull();
  });

  // Done when 3: after an unclear answer the card says so once more.
  it("says the last answer did not decide it when the person was asked again", async () => {
    serve(proposal({ askedAgain: true }));
    show();
    expect(await screen.findByText("Your last answer did not say whether to split. Choose below, or say it another way.")).toBeTruthy();
  });

  it("falls back to the plain answer box when the proposal cannot be loaded", async () => {
    serve(new Error('Unknown field "splitProposal" on type "Issue".'));
    show();
    await waitFor(() => expect(sent("splitProposal").length).toBe(1));
    expect(screen.getByRole("textbox", { name: "Your answer" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Accept split" })).toBeNull();
  });

  it("disables both buttons while a decision is on its way, and reports a refusal", async () => {
    serve(proposal());
    let refuse: (error: Error) => void = () => {};
    const { onError } = show();
    const accept = await screen.findByRole("button", { name: "Accept split" });
    vi.mocked(gql).mockImplementationOnce(() => new Promise((_, reject) => (refuse = reject)));
    await userEvent.click(accept);
    expect((screen.getByRole("button", { name: "Accept split" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Reject" }) as HTMLButtonElement).disabled).toBe(true);
    refuse(new Error("EX-3 has moved on since this split was proposed; plan it again"));
    await waitFor(() => expect(onError).toHaveBeenCalledWith("EX-3 has moved on since this split was proposed; plan it again"));
  });

  it("shows an ordinary question as before, with no card", async () => {
    serve(null);
    show();
    await waitFor(() => expect(sent("splitProposal").length).toBe(1));
    expect(screen.getByRole("button", { name: "Answer and resume" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Accept split" })).toBeNull();
  });
});
