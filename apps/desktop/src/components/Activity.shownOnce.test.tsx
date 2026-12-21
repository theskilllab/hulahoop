/**
 * The comment a blocked task's card shows is shown once: in the card, not
 * again in the list under it. This holds for the three cards (an agent's
 * question, a server note on a stopped turn, a split proposal), under the
 * All and Comments filters, and in the Mac, iPhone and iPad layouts. Once the
 * card is gone the comment is listed again, with its answer beside it.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Comment, type Issue } from "../api";

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), gql: vi.fn() }));

import { atPhoneWidth, resetWidth } from "../test/device";
import { atTablet, leaveTablet } from "../test/tablet";
import Activity from "./Activity";

/** A split proposal as `Issue.splitProposal` returns it. Invented text. */
const proposal = {
  id: "sp1",
  reason: "The column and its docs ship apart.",
  proposedBy: "Architect",
  createdAt: "2026-12-08T10:00:00Z",
  subTasks: [
    { position: 1, title: "Add the column", plan: "Add it.", repository: "api", after: [] },
    { position: 2, title: "Document the column", plan: "Say so.", repository: "docs", after: [] },
  ],
  keeps: [],
  replaces: [],
  askedAgain: false,
  readsAnswers: true,
};

/** A turn a reading stopped, as `Issue.stoppedTurn` returns it. Invented names. */
const stoppedTurn = { runId: "r1", agent: "Mason", nextAgent: "Proofer", reader: "Jev", probability: 0.93, read: "asking you something" };

/** Answers the two loads of the blocked card by query name. */
function serve({ split = null, stopped = null }: { split?: unknown; stopped?: unknown } = {}) {
  vi.mocked(gql).mockImplementation(async (query: string) => {
    if (query.includes("splitProposal")) return { issue: { id: "i1", splitProposal: split } };
    if (query.includes("stoppedTurn")) return { issue: { id: "i1", stoppedTurn: stopped } };
    return {};
  });
}

const loads = (field: string) => vi.mocked(gql).mock.calls.filter(([query]) => query.includes(field)).length;

const comment = (over: Partial<Comment> & { id: string }): Comment => ({
  author: "you",
  authorType: "human",
  body: "A note.",
  pinned: false,
  createdAt: "2026-02-01T09:00:00Z",
  answersCommentId: null,
  ...over,
});

const ASK = "Should the export be CSV or JSON?";
const NOTE = "Jev read Mason's closing message as asking you something (0.93), so the task waits for you.";
const SPLIT = "I propose splitting this task into 2 sub-tasks.";

const ask = comment({ id: "q1", author: "Developer", authorType: "agent", body: ASK, pinned: true, createdAt: "2026-02-01T10:00:00Z" });
const note = comment({ id: "n1", author: "Hulahoop", authorType: "server", body: NOTE, pinned: true, createdAt: "2026-02-01T10:00:00Z" });
const split = comment({ id: "q2", author: "Architect", authorType: "agent", body: SPLIT, pinned: true, createdAt: "2026-02-01T10:00:00Z" });
const earlier = comment({ id: "c0", body: "Please export the orders.", createdAt: "2026-02-01T09:00:00Z" });
const answer = comment({ id: "a1", body: `Answer to "${ASK}":\n\nJSON, please.`, createdAt: "2026-02-01T11:00:00Z", answersCommentId: "q1" });

const task = (comments: Comment[], over: Partial<Issue> = {}) =>
  ({ id: "i1", status: "in_progress", runs: [], subTasks: [], comments, pinnedCommentId: null, blockedBy: null, ...over }) as unknown as Issue;
const blockedOn = (pinned: Comment, others: Comment[] = [earlier]) =>
  task([pinned, ...others], { status: "blocked", pinnedCommentId: pinned.id });
/** The same task after the person answered: no longer blocked, the pin still on the question. */
const answered = () => task([answer, ask, earlier], { status: "in_progress", pinnedCommentId: "q1" });

const show = (issue: Issue) =>
  render(<Activity issue={issue} agents={[]} draft="" onDraft={vi.fn()} onOpenTranscript={vi.fn()} onOpenTask={vi.fn()} onChanged={vi.fn()} onError={vi.fn()} />);

const row = (id: string) => document.getElementById(`comment-${id}`);
const list = () => document.querySelector(".act-list") as HTMLElement | null;
const listRows = () => Array.from(list()?.children ?? []);
/** How often `text` appears in the page's text. */
const timesShown = (text: string) => (document.body.textContent ?? "").split(text).length - 1;
const heading = () => (document.getElementById("activity-head") as HTMLElement).textContent ?? "";
const showOnly = (label: "All" | "Comments") =>
  fireEvent.click(within(screen.getByRole("group", { name: "Show" })).getByRole("button", { name: label }));

const LAYOUTS = [
  { layout: "Mac", enter: async () => {}, leave: () => {} },
  { layout: "iPhone", enter: async () => atPhoneWidth(), leave: resetWidth },
  { layout: "iPad", enter: atTablet, leave: leaveTablet },
];

describe.each(LAYOUTS)("the comment a card shows, in the $layout layout", ({ enter, leave }) => {
  beforeEach(async () => {
    cleanup();
    vi.mocked(gql).mockReset();
    serve();
    Element.prototype.scrollIntoView = vi.fn();
    vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
    await enter();
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    leave();
  });

  // Done when 1: the agent's question.
  it("shows an agent's question in the card and not in the list while the task is blocked", async () => {
    show(blockedOn(ask));
    await waitFor(() => expect(loads("splitProposal")).toBeGreaterThan(0));
    const card = screen.getByRole("region", { name: "Question from the agent" });
    expect(card.textContent).toContain(ASK);
    expect(row("q1")).toBeNull();
    expect(row("c0")).toBeTruthy();
    expect(timesShown(ASK)).toBe(1);
  });

  // Done when 1: the server's note on a stopped turn.
  it("shows the server's note in the stopped-turn card and not in the list while the task is blocked", async () => {
    serve({ stopped: stoppedTurn });
    show(blockedOn(note));
    expect(await screen.findByText(/Jev read this turn as asking you something \(0\.93\)/)).toBeTruthy();
    expect(list()?.querySelector("li.qa-reason")).toBeNull();
    expect(row("n1")).toBeNull();
    expect(timesShown(NOTE)).toBe(1);
  });

  // Done when 1: the split proposal.
  it("shows a split proposal in its card and leaves its question out of the list while the task is blocked", async () => {
    serve({ split: proposal });
    show(blockedOn(split));
    expect(await screen.findByRole("button", { name: "Accept split" })).toBeTruthy();
    expect(row("q2")).toBeNull();
    expect(list()?.textContent ?? "").not.toContain(SPLIT);
    expect(row("c0")).toBeTruthy();
  });

  // Done when 2: back in the list, with the answer beside it, once answered.
  it("lists the question with its answer once the person answered", () => {
    show(answered());
    expect(screen.queryByRole("region", { name: "Question from the agent" })).toBeNull();
    const question = row("q1") as HTMLElement;
    const reply = row("a1") as HTMLElement;
    expect(question).toBeTruthy();
    expect(reply).toBeTruthy();
    expect(question.textContent).toContain(ASK);
    expect(within(question).getByRole("button", { name: /Answered/ })).toBeTruthy();
    expect(Math.abs(listRows().indexOf(question) - listRows().indexOf(reply))).toBe(1);
    fireEvent.click(within(reply).getByRole("button", { name: /Developer's question/ }));
    expect(document.activeElement?.id).toBe("comment-q1");
    expect(timesShown(ASK)).toBe(1);
  });

  // Done when 3: the pin alone does not leave a comment out.
  it("still lists a pinned, answered question on a task that is no longer blocked", () => {
    const issue = answered();
    expect(issue.pinnedCommentId).toBe("q1");
    show(issue);
    expect(row("q1")).toBeTruthy();
  });

  it("still lists a pinned server note on a task that is no longer blocked", () => {
    show(task([note, earlier], { status: "in_progress", pinnedCommentId: "n1" }));
    expect(list()?.querySelector("li.qa-reason")?.textContent).toContain(NOTE);
  });

  // Done when 4: the same under the Comments filter.
  it("leaves the card's comment out under the Comments filter, and lists it there after the answer", async () => {
    show(blockedOn(ask));
    showOnly("Comments");
    await waitFor(() => expect(loads("splitProposal")).toBeGreaterThan(0));
    expect(screen.getByRole("region", { name: "Question from the agent" }).textContent).toContain(ASK);
    expect(row("q1")).toBeNull();
    expect(row("c0")).toBeTruthy();
    cleanup();

    show(answered());
    showOnly("Comments");
    expect(row("q1")).toBeTruthy();
    expect(row("a1")).toBeTruthy();
  });

  it("leaves the stopped-turn note out under the Comments filter", async () => {
    serve({ stopped: stoppedTurn });
    show(blockedOn(note));
    showOnly("Comments");
    expect(await screen.findByText(/Jev read this turn as/)).toBeTruthy();
    expect(list()?.querySelector("li.qa-reason")).toBeNull();
    expect(timesShown(NOTE)).toBe(1);
  });

  it("counts in the heading only the comments the list holds", async () => {
    show(blockedOn(ask));
    await waitFor(() => expect(loads("splitProposal")).toBeGreaterThan(0));
    expect(heading()).toContain("1 comment,");
    cleanup();

    show(answered());
    expect(heading()).toContain("3 comments");
  });

  it("draws no 'Nothing yet' line under a card that holds the task's only comment", async () => {
    show(blockedOn(ask, []));
    await waitFor(() => expect(loads("splitProposal")).toBeGreaterThan(0));
    expect(screen.getByRole("region", { name: "Question from the agent" })).toBeTruthy();
    expect(screen.queryByText(/Nothing yet/)).toBeNull();
  });

  it("keeps the list whole on a parent blocked by its sub-tasks", () => {
    show(task([ask, earlier], { status: "blocked", pinnedCommentId: "q1", waitsOnSubTasks: true }));
    expect(screen.getByText("Waiting on its sub-tasks")).toBeTruthy();
    expect(row("q1")).toBeTruthy();
    expect(heading()).toContain("2 comments");
  });
});
