import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { gql, type Agent, type Comment, type Issue, type Run } from "../api";

const room = vi.hoisted(() => ({
  running: 1,
  waiting: 1,
  freeMemoryBytes: 1_100_000_000,
  freeDiskBytes: 0,
  freeCpuCores: 0,
  maxRuns: 4,
  paused: 0,
  reportedAt: "2026-01-01T00:00:00Z",
}));
vi.mock("../api", () => ({ addComment: vi.fn(), gql: vi.fn(), loadRunnerCapacity: vi.fn(async () => room) }));

import { publishRunnerCapacity } from "../runnerCapacity";
import Activity, { BlockedQuestion, CommentItem, RunCard } from "./Activity";

const run = (over: Partial<Run> = {}): Run => ({
  id: "r1",
  agentId: "a1",
  status: "succeeded",
  attempt: 1,
  adapter: "pi",
  flags: [],
  headBookmark: null,
  headRevision: null,
  diffSha: null,
  commitName: null,
  commitEmail: null,
  prUrl: null,
  prNumber: null,
  blockedBy: null,
  projectName: null,
  error: null,
  tokensIn: 0,
  tokensOut: 0,
  startedAt: "2026-01-01T00:00:00Z",
  finishedAt: "2026-01-01T00:01:00Z",
  model: "anthropic/claude-sonnet-4",
  ...over,
});

describe("RunCard", () => {
  it("says which credential the run started with, next to the model", () => {
    render(<RunCard run={run({ credentialSource: "Claude subscription" })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    const meta = document.querySelector(".run-meta") as HTMLElement;
    expect(meta.textContent).toContain("anthropic/claude-sonnet-4");
    expect(meta.textContent).toContain("Credential: Claude subscription");
  });

  it("shows the failure reason, with the agent's last output folded away", () => {
    render(
      <RunCard
        run={run({ status: "failed", error: "the agent exited with Some(1).\n{\"type\":\"delta\"}" })}
        agentName="Reviewer"
        onOpenTranscript={vi.fn()}
      />,
    );
    expect((document.querySelector(".run-why") as HTMLElement).textContent).toBe("the agent exited with Some(1).");
    expect((document.querySelector(".run-tail pre") as HTMLElement).textContent).toBe('{"type":"delta"}');
  });

  // Done when 5: a turn a reading stopped names the model, what it read and how surely.
  it("says how the decision model read a turn it stopped, only when Hulahoop acted on it", () => {
    const decision = { kind: "turn_ending", answer: "asking_a_person", probability: 0.93, reader: "Jev" };
    const { unmount } = render(
      <RunCard run={run({ decisions: [{ ...decision, used: true }] })} agentName="Builder" onOpenTranscript={vi.fn()} />,
    );
    expect(screen.getByText(/Jev read it as unable to go on until a person answers \(0\.93\)/)).toBeTruthy();
    expect(screen.queryByText(/Read by/)).toBeNull();
    unmount();

    const needs = { kind: "needs_person", answer: "a_secret", probability: 0.8, reader: "Jev", used: true };
    const second = render(
      <RunCard run={run({ decisions: [{ ...decision, used: false }, needs] })} agentName="Builder" onOpenTranscript={vi.fn()} />,
    );
    expect(screen.getByText(/Jev read it as .*\(0\.80\)/)).toBeTruthy();
    second.unmount();

    render(<RunCard run={run({ decisions: [{ ...decision, used: false }] })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(screen.queryByText(/read it as/)).toBeNull();
    expect(screen.queryByText(/Read by/)).toBeNull();
  });

  it("keeps the failure reading's line as it was", () => {
    const failure = { kind: "failure", answer: "auth", probability: 0.95, reader: "Jev", used: true };
    render(<RunCard run={run({ status: "failed", decisions: [failure] })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(screen.getByText(/Read by Jev \(0\.95\)/)).toBeTruthy();
    expect(screen.queryByText(/read it as/)).toBeNull();
  });

  it("starts its meta line with the lines its head adds and removes", () => {
    render(<RunCard run={run({ additions: 43, deletions: 1 } as Partial<Run>)} agentName="Builder" onOpenTranscript={vi.fn()} />);
    const meta = document.querySelector(".run-meta") as HTMLElement;
    const stat = meta.querySelector(".diff-stat") as HTMLElement;
    expect(stat, "the meta line has a diff stat").toBeTruthy();
    expect(meta.firstElementChild, "the stat comes first").toBe(stat);
    expect(stat.getAttribute("aria-label")).toBe("43 added, 1 removed");
    expect((stat.querySelector(".diff-plus") as HTMLElement).textContent).toBe("+43");
    expect((stat.querySelector(".diff-minus") as HTMLElement).textContent).toBe("−1");
    expect(meta.textContent).toMatch(/^\+43 −1 · anthropic\/claude-sonnet-4/);
  });

  it("shows +0 −0 for a head that changed no counted line", () => {
    render(<RunCard run={run({ additions: 0, deletions: 0 } as Partial<Run>)} agentName="Builder" onOpenTranscript={vi.fn()} />);
    const stat = document.querySelector(".run-meta .diff-stat") as HTMLElement;
    expect(stat, "zero is a count").toBeTruthy();
    expect(stat.textContent).toBe("+0 −0");
  });

  it("shows no diff size for a run that published no head", () => {
    render(<RunCard run={run({ additions: null, deletions: null } as Partial<Run>)} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(document.querySelector(".diff-stat")).toBeNull();
    expect((document.querySelector(".run-meta") as HTMLElement).textContent).toMatch(/^anthropic\/claude-sonnet-4/);
  });

  it("shows a diff size even when the run has no other meta", () => {
    render(
      <RunCard run={run({ model: null, startedAt: null, finishedAt: null, additions: 5, deletions: 2 } as Partial<Run>)} agentName="Builder" onOpenTranscript={vi.fn()} />,
    );
    const meta = document.querySelector(".run-meta") as HTMLElement;
    expect(meta, "the meta line is drawn for the counts alone").toBeTruthy();
    expect(meta.textContent?.trim()).toBe("+5 −2");
  });

  it("names the host login too", () => {
    render(<RunCard run={run({ credentialSource: "host login" })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(screen.getByText(/Credential: host login/)).toBeTruthy();
  });

  it("leaves the line out for runs recorded before it existed", () => {
    render(<RunCard run={run({ credentialSource: null })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(screen.queryByText(/Credential:/)).toBeNull();
  });

  it("warns when the run had no agent sandbox, and only then", () => {
    const { unmount } = render(<RunCard run={run({ sandbox: "off" })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(screen.getByText("Ran without the agent sandbox")).toBeTruthy();
    unmount();
    render(<RunCard run={run({ sandbox: "bwrap:0123456789abcdef" })} agentName="Builder" onOpenTranscript={vi.fn()} />);
    expect(screen.queryByText(/without the agent sandbox/)).toBeNull();
  });

  it("a queued run's card says Queued and no reason", () => {
    const reason = "Needs 3.1 GB more memory to start";
    publishRunnerCapacity(room);
    const { container } = render(
      <RunCard run={run({ status: "queued", waitReason: reason, waitDetail: "Needs about 4.5 GB; 1.4 GB is left for it." })} agentName="Builder" onOpenTranscript={vi.fn()} />,
    );
    expect(container.textContent).toContain("Queued");
    expect(container.textContent).not.toContain(reason);
    expect(container.textContent).not.toContain("Needs about");
    expect(container.querySelector(`[title="${reason}"]`)).toBeNull();
  });
});

// jsdom has no layout: pretend every text box is far taller than the clamp.
beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(1000);
  const computed = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((el) => {
    const style = computed(el);
    return new Proxy(style, { get: (target, key) => (key === "fontSize" ? "16px" : Reflect.get(target, key)) });
  });
});

const comment = (over: Partial<Comment> = {}): Comment => ({
  id: "c1",
  author: "Developer",
  authorType: "agent",
  body: "Done.",
  pinned: false,
  createdAt: "2026-01-01T00:00:00Z",
  ...over,
});

describe("comments never carry an Open transcript link", () => {
  it("even an agent comment that came from a run", () => {
    render(<CommentItem comment={comment({ runId: "r1" })} mentions={[]} />);
    expect(screen.queryByText("Open transcript")).toBeNull();
  });
});

describe("agent runs fold long summaries", () => {
  it("shows Show more on a long run summary and expands it", () => {
    render(<RunCard run={run({ summary: "line\n\n".repeat(40) })} agentName="Reviewer" onOpenTranscript={vi.fn()} />);
    const more = screen.getByRole("button", { name: "Show more" });
    fireEvent.click(more);
    expect(screen.getByRole("button", { name: "Show less" })).toBeTruthy();
  });

  it("leaves a short run summary unfolded", () => {
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(10);
    render(<RunCard run={run({ summary: "Short." })} agentName="Reviewer" onOpenTranscript={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  });

  it("keeps the run's own Open transcript button", () => {
    render(<RunCard run={run()} agentName="Reviewer" onOpenTranscript={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Open transcript" })).toBeTruthy();
  });
});

describe("running an agent again", () => {
  const agents = [{ id: "a1", name: "Reviewer" }] as Agent[];
  const task = (runs: Run[], over: Partial<Issue> = {}) =>
    ({ id: "i1", status: "in_progress", runs, comments: [], runsSinceCap: runs.length, runLimit: 12, ...over }) as unknown as Issue;
  const show = (issue: Issue, onChanged = vi.fn()) =>
    render(
      <Activity issue={issue} agents={agents} draft="" onDraft={vi.fn()} onOpenTranscript={vi.fn()} onOpenTask={vi.fn()} onChanged={onChanged} onError={vi.fn()} />,
    );

  it("starts the same agent from the same work when the newest run timed out", async () => {
    const onChanged = vi.fn();
    vi.mocked(gql).mockResolvedValue({ startRun: { id: "r3" } });
    show(
      task([
        run({ id: "r1", status: "succeeded", createdAt: "2026-01-01T00:00:00Z" }),
        run({ id: "r2", status: "timed_out", parentRunId: "r1", createdAt: "2026-01-01T01:00:00Z" }),
      ]),
      onChanged,
    );
    const again = screen.getAllByRole("button", { name: "Run Reviewer again" });
    expect(again).toHaveLength(1);
    fireEvent.click(again[0]);
    await vi.waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(vi.mocked(gql).mock.calls.at(-1)?.[1]).toEqual({ issue: "i1", agent: "a1", parent: "r1" });
  });

  it("is not offered after a success, while a run is live, or at the run limit", () => {
    show(task([run({ id: "r1", status: "succeeded", createdAt: "2026-01-01T00:00:00Z" })]));
    expect(screen.queryByRole("button", { name: "Run Reviewer again" })).toBeNull();
    cleanup();
    show(
      task([
        run({ id: "r1", status: "failed", createdAt: "2026-01-01T00:00:00Z" }),
        run({ id: "r2", status: "running", createdAt: "2026-01-01T01:00:00Z" }),
      ]),
    );
    expect(screen.queryByRole("button", { name: "Run Reviewer again" })).toBeNull();
    cleanup();
    show(task([run({ id: "r1", status: "failed", createdAt: "2026-01-01T00:00:00Z" })], { runsSinceCap: 12 }));
    expect(screen.queryByRole("button", { name: "Run Reviewer again" })).toBeNull();
  });

  it("is not offered on a blocked task, which is resumed instead", () => {
    show(task([run({ id: "r1", status: "failed", createdAt: "2026-01-01T00:00:00Z" })], { status: "blocked" }));
    expect(screen.queryByRole("button", { name: "Run Reviewer again" })).toBeNull();
  });
});

describe("a blocked task", () => {
  const pinned = (authorType: string, body: string) =>
    ({ id: "c1", author: authorType === "agent" ? "Developer" : "Hulahoop", authorType, body, pinned: true, createdAt: "2026-01-01T00:00:00Z", runId: null, mentions: [] }) as unknown as Comment;
  const blocked = { id: "i1", status: "blocked", blockedBy: null } as unknown as Issue;
  beforeEach(() => { cleanup(); vi.mocked(gql).mockReset(); vi.mocked(gql).mockResolvedValue({}); });

  it("shows why Hulahoop stopped it, with one Resume button and nothing to answer", async () => {
    const onChanged = vi.fn();
    render(<BlockedQuestion issue={blocked} onChanged={onChanged} onError={() => {}}
      question={pinned("server", "`In progress` has taken 6 turns, which is the limit this workflow sets.")} />);
    expect(screen.getByText("Hulahoop stopped the task")).toBeTruthy();
    expect(screen.getByText(/has taken 6 turns/)).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: "Answer and resume" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Resume" }));
    await vi.waitFor(() => expect(onChanged).toHaveBeenCalled());
    const resumed = vi.mocked(gql).mock.calls.filter(([query]) => query.includes("resumeIssue"));
    expect(resumed.map(([, variables]) => variables)).toEqual([{ id: "i1", answer: "" }]);
  });

  it("offers Resume alone when a person blocked it without a question", () => {
    render(<BlockedQuestion issue={blocked} question={null} onChanged={() => {}} onError={() => {}} />);
    expect(screen.getByText("This task is blocked")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect((screen.getByRole("button", { name: "Resume" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("still asks for an answer to an agent's question", async () => {
    render(<BlockedQuestion issue={blocked} question={pinned("agent", "Which database?")} onChanged={() => {}} onError={() => {}} />);
    expect(screen.getByText("Question from Developer")).toBeTruthy();
    const button = screen.getByRole("button", { name: "Answer and resume" }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.change(screen.getByRole("textbox", { name: "Your answer" }), { target: { value: " Postgres " } });
    fireEvent.click(button);
    const resumed = () => vi.mocked(gql).mock.calls.filter(([query]) => query.includes("resumeIssue"));
    await vi.waitFor(() => expect(resumed().length).toBe(1));
    expect(resumed()[0][1]).toEqual({ id: "i1", answer: "Postgres" });
  });
});

describe("a question and its answer in the thread", () => {
  const ask = comment({ id: "q1", author: "Developer", authorType: "agent", body: "Should the export be CSV or JSON?", pinned: true, createdAt: "2026-02-01T10:00:00Z" });
  const stop = comment({ id: "s1", author: "server", authorType: "server", body: "The host ran out of disk.", pinned: true, createdAt: "2026-02-01T10:00:00Z" });
  const reply = comment({
    id: "a1",
    author: "you",
    authorType: "human",
    body: 'Answer to "Should the export be CSV or JSON?":\n\nJSON, please.',
    createdAt: "2026-02-01T11:00:00Z",
    answersCommentId: "q1",
  });
  const after = comment({ id: "c9", author: "you", authorType: "human", body: "Also add a header row.", createdAt: "2026-02-01T12:00:00Z" });
  const task = (comments: Comment[], over: Partial<Issue> = {}) =>
    ({ id: "i1", status: "in_progress", runs: [], comments, pinnedCommentId: null, blockedBy: null, ...over }) as unknown as Issue;
  const show = (issue: Issue) =>
    render(<Activity issue={issue} agents={[]} draft="" onDraft={vi.fn()} onOpenTranscript={vi.fn()} onOpenTask={vi.fn()} onChanged={vi.fn()} onError={vi.fn()} />);
  const item = (id: string) => document.getElementById(`comment-${id}`) as HTMLElement;

  beforeEach(() => {
    cleanup();
    Element.prototype.scrollIntoView = vi.fn();
  });

  it("styles an agent's question and names who asked", () => {
    show(task([reply, ask]));
    expect(item("q1").classList.contains("qa-question")).toBe(true);
    expect(item("q1").textContent).toContain("Question from Developer");
  });

  it("styles a server's blocked reason apart from a question", () => {
    show(task([stop]));
    const li = document.querySelector("li.qa-reason") as HTMLElement;
    expect(li).toBeTruthy();
    expect(li.classList.contains("qa-question")).toBe(false);
    expect(li.textContent).toContain("The host ran out of disk.");
  });

  it("styles the answer, shows only the person's words and jumps to its question", () => {
    show(task([after, reply, ask]));
    const li = item("a1");
    expect(li.classList.contains("qa-answer")).toBe(true);
    expect(li.classList.contains("qa-question")).toBe(false);
    expect(li.textContent).toContain("Answer");
    expect(li.textContent).toContain("JSON, please.");
    expect(li.textContent).not.toContain("Should the export be CSV or JSON?");
    fireEvent.click(within(li).getByRole("button", { name: /Developer's question/ }));
    expect(document.activeElement?.id).toBe("comment-q1");
  });

  it("draws a later comment by the same person as an ordinary comment", () => {
    show(task([after, reply, ask]));
    const li = item("c9");
    expect(li).toBeTruthy();
    expect(li.classList.contains("qa")).toBe(false);
    expect(li.className).not.toMatch(/qa-/);
  });

  it("says an open question waits for an answer, and an answered one is answered and still a question", () => {
    show(task([ask], { status: "blocked", pinnedCommentId: "q1" }));
    expect(screen.getByRole("region", { name: "Question from the agent" }).textContent).toContain("Waiting for an answer");
    expect(item("q1")).toBeNull();
    cleanup();
    show(task([after, reply, ask], { pinnedCommentId: "q1" }));
    expect(item("q1").classList.contains("qa-question")).toBe(true);
    expect(item("q1").textContent).toContain("Answered");
    expect(item("q1").textContent).not.toContain("Waiting for an answer");
  });

  it("an answered question jumps to its answer", () => {
    show(task([after, reply, ask]));
    fireEvent.click(within(item("q1")).getByRole("button", { name: /Answered/ }));
    expect(document.activeElement?.id).toBe("comment-a1");
  });

  it("the blocked box uses the question and reason styles", () => {
    render(<BlockedQuestion issue={{ id: "i1", blockedBy: null }} question={ask} onChanged={() => {}} onError={() => {}} />);
    expect((screen.getByRole("region", { name: "Question from the agent" }) as HTMLElement).classList.contains("qa-question")).toBe(true);
    cleanup();
    render(<BlockedQuestion issue={{ id: "i1", blockedBy: null }} question={stop} onChanged={() => {}} onError={() => {}} />);
    expect((screen.getByRole("region", { name: "Why the task is blocked" }) as HTMLElement).classList.contains("qa-reason")).toBe(true);
  });
});

describe("a parent's activity with its sub-tasks", () => {
  beforeEach(cleanup);
  const stats = (runs: number, failedRuns: number, turns: number) => ({
    runs,
    failedRuns,
    turns,
    toolCalls: 0,
    tokens: 0,
    apiEquivalentUsd: 0,
    activeMinutes: 0,
  });
  const own = stats(1, 0, 2);
  const parent = (id = "p1") =>
    ({
      id,
      key: "HUL-1",
      title: "Checkout",
      status: "in_progress",
      comments: [],
      runsSinceCap: 1,
      runLimit: 12,
      stats: own,
      runs: [run({ id: "r-own", issueId: id, status: "failed", createdAt: "2026-01-01T00:00:00Z" } as Partial<Run>)],
      subTaskRuns: [
        run({ id: "r-sub", issueId: "s1", status: "failed", createdAt: "2026-01-01T02:00:00Z", startedAt: "2026-01-01T02:00:00Z" } as Partial<Run>),
      ],
      subTasks: [{ id: "s1", key: "HUL-2", title: "Basket", status: "in_progress" }],
      effort: {
        total: stats(2, 1, 6),
        tasks: [
          { issue: { id, key: "HUL-1", title: "Checkout", status: "in_progress" }, stats: own },
          { issue: { id: "s1", key: "HUL-2", title: "Basket", status: "in_progress" }, stats: stats(1, 1, 4) },
        ],
      },
    }) as unknown as Issue;
  const agents = [{ id: "a1", name: "Reviewer" }] as Agent[];
  const props = (issue: Issue, onOpenTask = vi.fn()) => ({
    issue,
    agents,
    draft: "",
    onDraft: vi.fn(),
    onOpenTranscript: vi.fn(),
    onChanged: vi.fn(),
    onError: vi.fn(),
    onOpenTask,
  });
  const show = (issue: Issue, onOpenTask = vi.fn()) => render(<Activity {...props(issue, onOpenTask)} />);
  const card = (id: string) => document.getElementById(`run-${id}`);
  const turns = () => {
    const dt = Array.from(document.querySelectorAll("dl.effort dt")).find((node) => node.textContent === "Turns");
    return dt?.nextElementSibling?.textContent;
  };

  it("defaults to With sub-tasks: the totals, the table and the sub-tasks' runs, each tagged with its key", () => {
    const onOpenTask = vi.fn();
    show(parent(), onOpenTask);
    expect(screen.getByRole("button", { name: "With sub-tasks" }).getAttribute("aria-pressed")).toBe("true");
    expect(turns()).toBe("6");
    expect(screen.getByRole("group", { name: "Runs and cost by task" })).toBeTruthy();
    expect(card("r-own")).not.toBeNull();
    const sub = card("r-sub") as HTMLElement;
    expect(sub).not.toBeNull();
    expect((document.getElementById("activity-head") as HTMLElement).textContent).toContain("2 runs");

    const tag = within(sub).getByRole("button", { name: "HUL-2" });
    expect(tag.getAttribute("title")).toBe("Basket");
    fireEvent.click(tag);
    expect(onOpenTask).toHaveBeenCalledWith("s1");
    expect(within(card("r-own") as HTMLElement).queryByRole("button", { name: "HUL-1" })).toBeNull();
  });

  it("never offers to run a sub-task's run again from the parent", () => {
    show(parent());
    expect(within(card("r-sub") as HTMLElement).queryByRole("button", { name: "Run Reviewer again" })).toBeNull();
    expect(within(card("r-own") as HTMLElement).getByRole("button", { name: "Run Reviewer again" })).toBeTruthy();
  });

  it("This task only removes the sub-tasks' runs and the table, and shows the task's own stats", () => {
    show(parent());
    fireEvent.click(screen.getByRole("button", { name: "This task only" }));
    expect(card("r-sub")).toBeNull();
    expect(card("r-own")).not.toBeNull();
    expect(screen.queryByRole("group", { name: "Runs and cost by task" })).toBeNull();
    expect(turns()).toBe("2");
    expect((document.getElementById("activity-head") as HTMLElement).textContent).toContain("1 run");
  });

  it("starts each task on With sub-tasks again", () => {
    const { rerender } = show(parent("p1"));
    fireEvent.click(screen.getByRole("button", { name: "This task only" }));
    expect(card("r-sub")).toBeNull();
    rerender(<Activity {...props(parent("p2"))} />);
    expect(screen.getByRole("button", { name: "With sub-tasks" }).getAttribute("aria-pressed")).toBe("true");
    expect(card("r-sub")).not.toBeNull();
  });

  it("a task with no sub-tasks has no switch and shows what it shows today", () => {
    const issue = { ...parent(), subTasks: [], subTaskRuns: [], effort: { total: own, tasks: [parent().effort!.tasks[0]] } } as unknown as Issue;
    show(issue);
    expect(screen.queryByRole("button", { name: "With sub-tasks" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Runs and cost by task" })).toBeNull();
    expect(turns()).toBe("2");
    expect(card("r-own")).not.toBeNull();
  });
});

describe("Lumi's changes in the activity", () => {
  const lumi = {
    id: "call-1",
    state: "done",
    text: "Started EX-5",
    activity: "started this task",
    reason: null,
    group: null,
    task: { issueId: "i1", key: "EX-5", title: "Water the ferns" },
    undo: "none",
    for: "Dana",
    forMe: true,
    createdAt: "2026-03-01T11:00:00Z",
  };
  const task = () =>
    ({
      id: "i1",
      status: "in_progress",
      runs: [run({ id: "r1", startedAt: "2026-03-01T12:00:00Z", createdAt: "2026-03-01T12:00:00Z" })],
      comments: [comment({ id: "c1", authorType: "human", author: "you", body: "Please start it.", createdAt: "2026-03-01T10:00:00Z" })],
      lumiActions: [lumi],
      pinnedCommentId: null,
      blockedBy: null,
    }) as unknown as Issue;
  const show = () =>
    render(<Activity issue={task()} agents={[]} draft="" onDraft={vi.fn()} onOpenTranscript={vi.fn()} onOpenTask={vi.fn()} onChanged={vi.fn()} onError={vi.fn()} />);
  const rows = () => [...document.querySelectorAll<HTMLElement>(".act-list > li")];
  const kind = (row: HTMLElement) =>
    row.classList.contains("lumi") ? "lumi" : row.id.startsWith("run-") ? "run" : row.id.startsWith("comment-") ? "comment" : "other";

  beforeEach(() => cleanup());

  it("sits between the comment and the run, newest first", () => {
    show();
    expect(rows().map(kind)).toEqual(["run", "lumi", "comment"]);
    expect(rows()[1].textContent).toContain("Lumi, for you");
    expect(rows()[1].textContent).toContain("started this task");
  });

  it("shows under Comments and not under Agent runs", () => {
    show();
    fireEvent.click(screen.getByRole("button", { name: "Comments" }));
    expect(rows().map(kind)).toEqual(["lumi", "comment"]);
    fireEvent.click(screen.getByRole("button", { name: "Agent runs" }));
    expect(rows().map(kind)).toEqual(["run"]);
  });
});

// Contract (plan D4 and T2, Done when 2 and 5): the panel's Activity draws the
// WaitingOnSubTasks card for a parent whose Blocked comes from its sub-tasks,
// and the ordinary blocked card for every other blocked task.
describe("a blocked parent's activity", () => {
  const subTask = (key: string, status: string) => ({ id: `id-${key}`, key, title: `Title ${key}`, status, assignee: null, currentRun: null });
  const task = (over: Partial<Issue> = {}) =>
    ({
      id: "p1",
      key: "HUL-101",
      status: "blocked",
      runs: [],
      comments: [],
      pinnedCommentId: null,
      blockedBy: null,
      runsSinceCap: 0,
      runLimit: 12,
      ...over,
    }) as unknown as Issue;
  const show = (issue: Issue, onOpenTask = vi.fn()) => {
    render(<Activity issue={issue} agents={[]} draft="" onDraft={vi.fn()} onOpenTranscript={vi.fn()} onOpenTask={onOpenTask} onChanged={vi.fn()} onError={vi.fn()} />);
    return onOpenTask;
  };
  const region = () => screen.getByRole("region", { name: "Why the task is blocked" });

  beforeEach(() => {
    cleanup();
    vi.mocked(gql).mockReset();
    vi.mocked(gql).mockResolvedValue({});
  });

  it("names the blocked sub-tasks, each opening its task, with no Resume and nothing about turns or moves", async () => {
    const onOpenTask = show(
      task({ waitsOnSubTasks: true, subTasks: [subTask("HUL-190", "done"), subTask("HUL-192", "blocked"), subTask("HUL-195", "blocked")] } as Partial<Issue>),
    );
    expect(within(region()).getByText("Waiting on its sub-tasks")).toBeTruthy();
    expect(screen.queryByText("This task is blocked")).toBeNull();
    expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
    expect(screen.queryByRole("button", { name: /resume/i })).toBeNull();
    expect(region().textContent).not.toMatch(/turns|Resuming|workflow/);
    fireEvent.click(within(region()).getByRole("button", { name: "HUL-195" }));
    expect(onOpenTask).toHaveBeenCalledWith("id-HUL-195");
    expect(vi.mocked(gql).mock.calls.filter(([query]) => query.includes("resumeIssue"))).toHaveLength(0);
  });

  it("keeps the ordinary card, its hint and Resume for a blocked task without sub-tasks", () => {
    show(task({ waitsOnSubTasks: false } as Partial<Issue>));
    expect(screen.getByText("This task is blocked")).toBeTruthy();
    expect(screen.getByText(/Resuming sends the task back to where it was, with a fresh count of turns/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(screen.queryByText("Waiting on its sub-tasks")).toBeNull();
  });

  it("keeps the ordinary card for a task the server does not report on (no field)", () => {
    show(task());
    expect(screen.getByText("This task is blocked")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
  });

  it("keeps the ordinary card and Resume for a parent blocked on its own account", () => {
    show(task({ waitsOnSubTasks: false, subTasks: [subTask("HUL-192", "blocked")] } as Partial<Issue>));
    expect(screen.getByText("This task is blocked")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(screen.queryByText("Waiting on its sub-tasks")).toBeNull();
  });
});

// A turn a person's comment started opens with the agent's first words, shown
// as a reply under that comment while the run is still running.
describe("the agent's reply to the comment that started its turn", () => {
  const agents = [{ id: "a1", name: "Developer" }] as Agent[];
  const asked = comment({ id: "p1", author: "you", authorType: "human", body: "Use ISO dates in the export.", createdAt: "2026-03-01T10:00:00Z" });
  const reply = comment({
    id: "w1",
    author: "Developer",
    authorType: "agent",
    body: "ISO dates it is. I will change the export first.",
    createdAt: "2026-03-01T10:01:00Z",
    runId: "r1",
    repliesToCommentId: "p1",
  });
  const SUMMARY = "Changed the export to ISO dates; the tests pass.";
  const closing = comment({ id: "s1", author: "Developer", authorType: "agent", body: SUMMARY, createdAt: "2026-03-01T10:20:00Z", runId: "r1" });
  const turn = (over: Partial<Run>) => run({ id: "r1", agentId: "a1", startedAt: "2026-03-01T10:00:30Z", createdAt: "2026-03-01T10:00:30Z", ...over });
  const task = (runs: Run[], comments: Comment[]) =>
    ({ id: "i1", status: "in_progress", runs, comments, pinnedCommentId: null, blockedBy: null }) as unknown as Issue;
  const show = (issue: Issue) =>
    render(<Activity issue={issue} agents={agents} draft="" onDraft={vi.fn()} onOpenTranscript={vi.fn()} onOpenTask={vi.fn()} onChanged={vi.fn()} onError={vi.fn()} />);
  const ids = () => [...document.querySelectorAll<HTMLElement>(".act-list > li")].map((row) => row.id);
  const times = (text: string) => (document.body.textContent ?? "").split(text).length - 1;

  beforeEach(() => cleanup());

  it("is drawn directly under the comment it answers, headed with the agent's name", () => {
    show(task([turn({ status: "running", finishedAt: null, summary: null })], [reply, asked]));
    expect(ids()).toEqual(["run-r1", "comment-p1", "comment-w1"]);
    const li = document.getElementById("comment-w1") as HTMLElement;
    expect(li.classList.contains("qa-reply")).toBe(true);
    expect(li.textContent).toContain("Developer replied");
    expect(li.textContent).toContain("ISO dates it is. I will change the export first.");
  });

  it("leaves the closing message shown exactly once after the run ends with a summary comment", () => {
    show(task([turn({ summary: SUMMARY })], [closing, reply, asked]));
    expect(times(SUMMARY)).toBe(1);
    expect(document.getElementById("comment-w1")?.classList.contains("qa-reply")).toBe(true);
  });

  it("still shows the run's summary on its card when the run left a reply and no summary comment", () => {
    show(task([turn({ summary: SUMMARY })], [reply, asked]));
    expect(times(SUMMARY)).toBe(1);
    const card = document.getElementById("run-r1") as HTMLElement;
    expect(card.textContent).toContain(SUMMARY);
  });
});
