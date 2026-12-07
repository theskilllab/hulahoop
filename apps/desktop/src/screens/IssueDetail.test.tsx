import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ISSUE_DETAIL_FIELDS, ISSUE_SUMMARY_FIELDS, type Agent, type Issue, type Milestone, type Project } from "../api";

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
) {
  const onChanged = vi.fn();
  const onClose = vi.fn();
  const onSaved = vi.fn();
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
      artifacts={[]}
      onNewArtifact={() => {}}
      onOpenArtifact={() => {}}
      onChanged={onChanged}
      onOpenTranscript={() => {}}
      onSaved={onSaved}
      onError={() => {}}
      {...(onOpenLiveView ? { onOpenLiveView } : {})}
    />,
  );
  return { onChanged, onClose, onSaved };
}

beforeEach(() => {
  api.gql.mockReset().mockResolvedValue({});
  api.updateIssue.mockReset().mockResolvedValue(undefined);
  api.moveIssue.mockReset().mockResolvedValue(undefined);
});

describe("IssueDetail properties use the shared dropdown", () => {
  it("has no native select", () => {
    setup();
    expect(document.querySelector("select")).toBeNull();
    for (const name of ["Status", "Priority", "Assignee", "Project", "Milestone"]) {
      expect(screen.getByRole("button", { name })).toBeTruthy();
    }
  });

  it("opens Priority as a popover with a check on the current value and saves the pick", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Priority" }));
    expect(document.querySelector(".sel-pop")).not.toBeNull();
    const current = screen.getAllByRole("option").filter((option) => option.getAttribute("aria-selected") === "true");
    expect(current).toHaveLength(1);
    expect(current[0].textContent).toMatch(/medium/i);
    await userEvent.click(screen.getByRole("option", { name: /high/i }));
    expect(api.updateIssue).toHaveBeenCalledWith("i1", { priority: "high" });
  });

  it("moves status through the popover", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Status" }));
    await userEvent.click(screen.getByRole("option", { name: /in progress/i }));
    expect(api.moveIssue).toHaveBeenCalledWith("i1", "in_progress");
  });

  it("cannot open Status when the workflow declares no moves", async () => {
    setup(issue({ moves: [] }));
    await userEvent.click(screen.getByRole("button", { name: "Status" }));
    expect(document.querySelector(".sel-pop")).toBeNull();
  });

  it("saves No project as a null project", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "Project" }));
    await userEvent.click(screen.getByRole("option", { name: "No project" }));
    expect(api.updateIssue).toHaveBeenCalledWith("i1", { projectId: null });
  });

  it("Escape closes the popover without saving and refocuses the control", async () => {
    setup();
    const trigger = screen.getByRole("button", { name: "Priority" });
    await userEvent.click(trigger);
    await userEvent.keyboard("{Escape}");
    expect(document.querySelector(".sel-pop")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(api.updateIssue).not.toHaveBeenCalled();
  });

  it("opens Assignee without a search row, even with six agents", async () => {
    const six = ["Ada", "Bea", "Cyd", "Dov", "Eli", "Fay"].map((name) => ({ id: `a-${name}`, name, adapter: "claude" }) as unknown as Agent);
    setup(issue(), six);
    await userEvent.click(screen.getByRole("button", { name: "Assignee" }));
    expect(document.querySelector(".sel-pop")).not.toBeNull();
    expect(screen.getAllByRole("option").length).toBeGreaterThan(4);
    expect(screen.queryByRole("textbox", { name: "Search Assignee" })).toBeNull();
  });

  it("opens none of its five dropdowns with a search row", async () => {
    setup(issue({ moves: ["in_progress", "in_review", "done", "blocked", "cancelled"] } as never), [
      { id: "a1", name: "Ada" },
      { id: "a2", name: "Bea" },
      { id: "a3", name: "Cyd" },
    ] as unknown as Agent[]);
    for (const name of ["Status", "Priority", "Assignee", "Project", "Milestone"]) {
      await userEvent.click(screen.getByRole("button", { name }));
      expect(document.querySelector(".sel-pop"), name).not.toBeNull();
      expect(screen.queryByPlaceholderText("Search…"), name).toBeNull();
      await userEvent.keyboard("{Escape}");
    }
  });
});

// The milestone dropdown offers open milestones only, always shows the task's own, and never renders empty.
describe("IssueDetail milestone choices", () => {
  const mixed = [
    { id: "m-open", projectId: "p1", title: "0.2.0", status: "open" },
    { id: "m-closed", projectId: "p1", title: "0.1.0", status: "closed" },
    { id: "m-loose", projectId: null, title: "Backlog", status: "open" },
    { id: "m-other", projectId: "p2", title: "Other 1.0", status: "open" },
  ] as unknown as Milestone[];
  const trigger = () => screen.getByRole("button", { name: "Milestone" });
  const offered = () => screen.getAllByRole("option").map((option) => option.textContent ?? "");

  it("a task with no milestone reads None", () => {
    setup(issue({ milestoneId: null }), [], undefined, mixed);
    expect(trigger().textContent).toContain("None");
  });

  it("does not offer a closed milestone", async () => {
    setup(issue({ milestoneId: null }), [], undefined, mixed);
    await userEvent.click(trigger());
    const names = offered();
    expect(names.some((name) => name.includes("0.2.0"))).toBe(true);
    expect(names.some((name) => name.includes("0.1.0"))).toBe(false);
  });

  it("offers a milestone that belongs to no project, and not another project's", async () => {
    setup(issue({ milestoneId: null }), [], undefined, mixed);
    await userEvent.click(trigger());
    const names = offered();
    expect(names.some((name) => name.includes("Backlog"))).toBe(true);
    expect(names.some((name) => name.includes("Other 1.0"))).toBe(false);
  });

  it("shows the task's own closed milestone, marked Completed", async () => {
    setup(issue({ milestoneId: "m-closed" }), [], undefined, mixed);
    expect(trigger().textContent).toContain("0.1.0");
    await userEvent.click(trigger());
    const own = screen.getAllByRole("option").find((option) => option.textContent?.includes("0.1.0"));
    expect(own?.textContent).toContain("Completed");
  });

  it("shows the title of a task's milestone that belongs to no project", () => {
    setup(issue({ milestoneId: "m-loose" }), [], undefined, mixed);
    expect(trigger().textContent).toContain("Backlog");
  });

  it("reads None when the task's milestone is in no loaded milestone", () => {
    setup(issue({ milestoneId: "m-gone" }), [], undefined, mixed);
    expect(trigger().textContent).toContain("None");
  });
});

// The owner does not want the task's repository in the sidebar, whatever the
// project; the split list below still names each linked task's repository.
describe("IssueDetail has no Repository line", () => {
  const term = (name: string) => Array.from(document.querySelectorAll("dt")).find((dt) => dt.textContent?.trim() === name);

  it.each([
    [
      "chosen by an agent",
      {
        repoName: "web",
        repoOpen: false,
        repoChoice: { agent: "Architect", reason: "The login page lives in web.", createdAt: "2026-12-01T10:00:00Z" },
      },
    ],
    ["not chosen yet", { repoName: null, repoChoice: null, repoOpen: true }],
    ["supplied by the project", { repoName: "api", repoChoice: null, repoOpen: false }],
  ])("shows no Repository row when the repository is %s", (_case, fields) => {
    setup(issue(fields as never));
    expect(term("Repository"), "a Repository row").toBeUndefined();
    expect(document.body.textContent).not.toMatch(/chosen by/);
    expect(document.body.textContent).not.toMatch(/Not chosen yet/);
  });

  it("the task panel's query no longer asks for the repository", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    const withoutSiblings = ISSUE_DETAIL_FIELDS.replace(/siblings \{[^}]*\}/, "");
    expect(selects(ISSUE_DETAIL_FIELDS, "repoOpen"), "ISSUE_DETAIL_FIELDS selects repoOpen").toBe(false);
    expect(selects(ISSUE_DETAIL_FIELDS, "repoChoice"), "ISSUE_DETAIL_FIELDS selects repoChoice").toBe(false);
    expect(selects(withoutSiblings, "repoName"), "ISSUE_DETAIL_FIELDS selects repoName outside siblings").toBe(false);
    for (const field of ["repoName", "repoOpen", "repoChoice"]) {
      expect(selects(ISSUE_SUMMARY_FIELDS, field), `ISSUE_SUMMARY_FIELDS selects ${field}`).toBe(false);
    }
  });
});

// HUL: work split across repositories. The task panel lists the linked tasks,
// their repository and where each stands in the merge order.
describe("IssueDetail lists the tasks it was split with", () => {
  const term = (name: string) => Array.from(document.querySelectorAll("dt")).find((dt) => dt.textContent?.trim() === name);
  const detail = (name: string) => term(name)?.nextElementSibling as HTMLElement | null | undefined;
  const sibling = (over: Record<string, unknown>) => ({
    id: "s1",
    key: "HUL-14",
    title: "Accept plus signs (web)",
    status: "backlog",
    repoName: "hulahoop-extensions",
    mergeOrder: 1,
    prNumber: null,
    prUrl: null,
    settled: false,
    ...over,
  });

  it("lists each sibling with its repository and whether it merges first", () => {
    setup(
      issue({
        key: "HUL-13",
        mergeOrder: 2,
        mergeAfter: ["HUL-14"],
        mergeBefore: [],
        siblings: [sibling({}), sibling({ id: "s2", key: "HUL-15", repoName: "docs", mergeOrder: 3 })],
      } as never),
    );
    const row = detail("Linked tasks");
    expect(row, "a Linked tasks row").toBeTruthy();
    const text = row!.textContent ?? "";
    expect(text).toContain("HUL-14");
    expect(text).toContain("hulahoop-extensions");
    expect(text).toContain("merges first");
    expect(text).toContain("HUL-15");
    expect(text).toContain("docs");
    expect(text).toContain("merges after this");
    expect(text.indexOf("HUL-14")).toBeLessThan(text.indexOf("HUL-15"));
  });

  it("links a sibling's pull request and says when it is settled", () => {
    setup(
      issue({
        mergeOrder: 2,
        mergeAfter: [],
        mergeBefore: [],
        siblings: [sibling({ prNumber: 7, prUrl: "https://github.com/acme/web/pull/7", settled: true, status: "done" })],
      } as never),
    );
    const row = detail("Linked tasks")!;
    const chip = row.querySelector("a[href='https://github.com/acme/web/pull/7']");
    expect(chip, "the sibling's pull request chip").not.toBeNull();
    expect(chip!.textContent).toContain("#7");
    expect(row.textContent).toMatch(/merged/);
  });

  it("says a cancelled sibling is cancelled", () => {
    setup(issue({ mergeOrder: 2, mergeAfter: [], mergeBefore: [], siblings: [sibling({ settled: true, status: "cancelled" })] } as never));
    expect(detail("Linked tasks")!.textContent).toMatch(/cancelled/);
  });

  it("has no Linked tasks row for a task that was never split", () => {
    setup(issue({ mergeOrder: null, mergeAfter: [], mergeBefore: [], siblings: [] } as never));
    expect(term("Linked tasks")).toBeUndefined();
  });

  // The card reads the board's summary; the panel reads the detail query.
  it("is fed by both queries", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    for (const field of ["mergeAfter", "mergeBefore"]) {
      expect(selects(ISSUE_SUMMARY_FIELDS, field), `ISSUE_SUMMARY_FIELDS selects ${field}`).toBe(true);
      expect(selects(ISSUE_DETAIL_FIELDS, field), `ISSUE_DETAIL_FIELDS selects ${field}`).toBe(true);
    }
    expect(ISSUE_DETAIL_FIELDS).toMatch(/siblings \{ id key title status repoName mergeOrder prNumber prUrl settled \}/);
    expect(selects(ISSUE_SUMMARY_FIELDS, "siblings"), "the board list does not load siblings").toBe(false);
  });

  // The task panel pairs an answer with its question from the detail query.
  it("asks each comment which comment it answers", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    const comments = ISSUE_DETAIL_FIELDS.match(/comments\(newestFirst: true\) \{.*$/m)?.[0] ?? "";
    expect(comments, "ISSUE_DETAIL_FIELDS selects comments").not.toBe("");
    expect(selects(comments, "answersCommentId"), "ISSUE_DETAIL_FIELDS comments select answersCommentId").toBe(true);
  });

  // A run card shows its diff size; only the task panel draws run cards, so
  // the lists' polled run fields stay as they are.
  it("asks each run for its diff size, in the detail query only", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    const runs = ISSUE_DETAIL_FIELDS.match(/runs \{.*$/m)?.[0] ?? "";
    expect(runs, "ISSUE_DETAIL_FIELDS selects runs").not.toBe("");
    for (const field of ["additions", "deletions"]) {
      expect(selects(runs, field), `ISSUE_DETAIL_FIELDS runs select ${field}`).toBe(true);
      expect(selects(ISSUE_SUMMARY_FIELDS, field), `ISSUE_SUMMARY_FIELDS selects ${field}`).toBe(false);
    }
  });
});

// The prototype's agent box sits in the side column: it follows a live run,
// or starts the agent the workflow names next. It is the panel's one way to
// start an agent.
describe("IssueDetail's agent box", () => {
  const agents = [
    { id: "a1", name: "Developer" },
    { id: "a2", name: "Reviewer" },
  ] as unknown as Agent[];
  const aside = () => screen.getByRole("complementary", { name: "Task properties" });
  const startRuns = () => api.gql.mock.calls.filter(([doc]) => String(doc).includes("startRun"));

  it("sits in the Task properties column", () => {
    setup(issue({ nextAgent: { id: "a1", name: "Developer" } } as never), agents);
    const box = screen.getByRole("region", { name: "Agent" });
    expect(aside().contains(box)).toBe(true);
    expect(box.textContent).toContain("The workflow names Developer next.");
  });

  it("starts the next agent once, with no agent chosen, and says so", async () => {
    const { onSaved, onChanged } = setup(issue({ nextAgent: { id: "a1", name: "Developer" } } as never), agents);
    await userEvent.click(screen.getByRole("button", { name: /Start agent/ }));
    expect(startRuns()).toHaveLength(1);
    const [doc, variables] = startRuns()[0];
    expect(doc).toMatch(/startRun\(issueId: \$id\)/);
    expect(doc).not.toMatch(/agentId/);
    expect(variables).toEqual({ id: "i1" });
    expect(onChanged).toHaveBeenCalled();
    expect(onSaved).toHaveBeenCalledWith("Agent started");
  });

  it("has no Start an agent now button any more", () => {
    setup(issue({ nextAgent: { id: "a1", name: "Developer" } } as never), agents);
    expect(screen.queryByRole("button", { name: "Start an agent now" })).toBeNull();
    expect(screen.getAllByRole("button", { name: /Start agent/ })).toHaveLength(1);
  });

  it("offers no start when the workflow names nobody next", () => {
    setup(issue({ nextAgent: null } as never), agents);
    expect(screen.queryByRole("region", { name: "Agent" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Start an? agent/ })).toBeNull();
  });

  it("follows a live run to its agent, and still offers to cancel it", async () => {
    const onOpenLiveView = vi.fn();
    setup(
      issue({
        status: "in_progress",
        currentRun: { id: "r1", agentId: "a2", status: "running", waitReason: null },
        nextAgent: null,
      } as never),
      agents,
      onOpenLiveView,
    );
    expect(screen.getByRole("region", { name: "Agent" }).textContent).toContain("Reviewer");
    expect(screen.getByRole("button", { name: "Cancel the run" })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: /Open live view/ }));
    expect(onOpenLiveView).toHaveBeenCalledWith("a2");
  });

  // Only the open task's panel needs who is next; the board does not pay for it.
  it("is fed by the task panel's query, and costs the board list nothing", () => {
    expect(ISSUE_DETAIL_FIELDS).toMatch(/nextAgent \{ id name \}/);
    expect(/\bnextAgent\b/.test(ISSUE_SUMMARY_FIELDS)).toBe(false);
  });
});

// The turn line says which turn the status is on, and never who takes it.
describe("IssueDetail's turn line", () => {
  const term = (name: string) => Array.from(document.querySelectorAll("dt")).find((dt) => dt.textContent?.trim() === name);
  const agents = [
    { id: "a1", name: "Architect" },
    { id: "a2", name: "Test Author" },
  ] as unknown as Agent[];

  it("has no Turn row when the server gives no turn number", () => {
    setup(issue({ status: "blocked", turnNumber: null, turnLimit: 6 } as never), agents);
    expect(term("Turn"), "a Turn row").toBeUndefined();
    expect(term("Turns"), "the old Turns row").toBeUndefined();
  });

  it("reads exactly the turn and, when near, the limit", () => {
    setup(issue({ status: "in_progress", turnNumber: 5, turnLimit: 6 } as never), agents);
    const row = term("Turn");
    expect(row, "a Turn row").toBeDefined();
    const value = row?.nextElementSibling?.textContent?.trim();
    expect(value).toBe("5th turn of 6");
    expect(value).not.toMatch(/Architect|Test Author|still to go/);
  });

  it("reads the first turn during the first run", () => {
    setup(issue({ status: "in_progress", turnNumber: 1, turnLimit: 6 } as never), agents);
    expect(term("Turn")?.nextElementSibling?.textContent?.trim()).toBe("1st turn");
  });

  it("is fed by the task panel's query, which no longer asks for the queue", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    expect(selects(ISSUE_DETAIL_FIELDS, "turnNumber"), "ISSUE_DETAIL_FIELDS selects turnNumber").toBe(true);
    expect(selects(ISSUE_DETAIL_FIELDS, "turnLimit"), "ISSUE_DETAIL_FIELDS selects turnLimit").toBe(true);
    expect(selects(ISSUE_DETAIL_FIELDS, "turnRemaining"), "ISSUE_DETAIL_FIELDS selects turnRemaining").toBe(false);
    expect(selects(ISSUE_DETAIL_FIELDS, "turnsUsed"), "ISSUE_DETAIL_FIELDS selects turnsUsed").toBe(false);
  });
});
