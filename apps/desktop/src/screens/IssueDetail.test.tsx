import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ISSUE_DETAIL_FIELDS, ISSUE_SUMMARY_FIELDS, type Agent, type Artifact, type Issue, type Milestone, type Project } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn(), updateIssue: vi.fn(), moveIssue: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import { publishRunnerCapacity } from "../runnerCapacity";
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
  artifacts: Artifact[] = [],
) {
  const onChanged = vi.fn();
  const onClose = vi.fn();
  const onSaved = vi.fn();
  const onOpen = vi.fn();
  const onOpenArtifact = vi.fn();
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
      artifacts={artifacts}
      onOpenArtifact={onOpenArtifact}
      onChanged={onChanged}
      onOpenTranscript={() => {}}
      onSaved={onSaved}
      onError={() => {}}
      issues={[]}
      onOpen={onOpen}
      {...(onOpenLiveView ? { onOpenLiveView } : {})}
    />,
  );
  return { onChanged, onClose, onSaved, onOpen, onOpenArtifact };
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

  it("shows a sub-task its parent's priority, with no choice and a link to where it is set", async () => {
    const { onOpen } = setup(issue({ priority: "high", parent: { id: "p", key: "HUL-9", title: "The parent", priority: "low" } }));
    expect(screen.queryByRole("button", { name: "Priority" })).toBeNull();
    const row = Array.from(document.querySelectorAll("dt")).find((dt) => dt.textContent === "Priority")!.nextElementSibling!;
    expect(row.textContent).toBe("Lowset onHUL-9");
    expect(within(row as HTMLElement).getByRole("img").getAttribute("aria-label")).toBe("Priority: Low");
    await userEvent.click(within(row as HTMLElement).getByRole("button", { name: "HUL-9" }));
    expect(onOpen).toHaveBeenCalledWith("p");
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

  it("says a parent's status follows its sub-tasks when it has no moves", async () => {
    const subTasks = [{ id: "s1", key: "HUL-2", title: "Basket", status: "blocked", priority: "medium", assignee: null, currentRun: null }];
    setup(issue({ status: "blocked", moves: [], subTasks } as unknown as Partial<Issue>));
    const status = screen.getByRole("button", { name: "Status" });
    expect(status.getAttribute("title")).toBe("Its status follows from its sub-tasks");
    expect(document.body.innerHTML).not.toContain("The workflow declares no moves from here");
  });

  it("keeps the workflow's wording for a task without sub-tasks and no moves", () => {
    setup(issue({ status: "blocked", moves: [], subTasks: [] } as unknown as Partial<Issue>));
    expect(screen.getByRole("button", { name: "Status" }).getAttribute("title")).toBe("The workflow declares no moves from here");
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
    // The task's pull request names its own repository; only the task's fields count here.
    const taskFields = ISSUE_DETAIL_FIELDS.replace(/pullRequest \{[^}]*\}/, "");
    expect(selects(taskFields, "repoOpen"), "ISSUE_DETAIL_FIELDS selects repoOpen").toBe(false);
    expect(selects(taskFields, "repoChoice"), "ISSUE_DETAIL_FIELDS selects repoChoice").toBe(false);
    expect(selects(taskFields, "repoName"), "ISSUE_DETAIL_FIELDS selects repoName").toBe(false);
    for (const field of ["repoName", "repoOpen", "repoChoice"]) {
      expect(selects(ISSUE_SUMMARY_FIELDS, field), `ISSUE_SUMMARY_FIELDS selects ${field}`).toBe(false);
    }
  });
});

// The side column says nothing about links between tasks: a parent's sub-tasks
// are in its Sub-tasks section, and a sub-task says "Part of" on its first line.
describe("IssueDetail has no Linked tasks entry", () => {
  const term = (name: string) => Array.from(document.querySelectorAll("dt")).find((dt) => dt.textContent?.trim() === name);
  const child = { id: "s1", key: "HUL-2", title: "A step", status: "todo", priority: "medium", assignee: null, currentRun: null };

  it("has none on a parent", () => {
    setup(issue({ parent: null, subTasks: [child] } as never));
    expect(term("Linked tasks")).toBeUndefined();
    expect(document.body.textContent).not.toContain("Linked tasks");
  });

  it("has none on a sub-task", () => {
    setup(issue({ parent: { id: "p", key: "HUL-9", title: "The parent" }, subTasks: [] } as never));
    expect(term("Linked tasks")).toBeUndefined();
    expect(document.body.textContent).not.toContain("Linked tasks");
  });

  it("has none on a task split across repositories, even when it is handed siblings", () => {
    setup(
      issue({
        mergeOrder: 2,
        mergeAfter: ["HUL-14"],
        mergeBefore: [],
        siblings: [{ id: "s1", key: "HUL-14", title: "Web side", status: "backlog", repoName: "web", mergeOrder: 1, prNumber: null, prUrl: null, settled: false }],
      } as never),
    );
    expect(term("Linked tasks")).toBeUndefined();
    expect(document.body.textContent).not.toContain("HUL-14");
    expect(document.body.textContent).not.toMatch(/merges first|merges after this/);
  });

  it("the panel's query asks for the parent and the sub-tasks, and no longer for siblings or the merge order", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    expect(ISSUE_DETAIL_FIELDS).toMatch(/parent \{ id key title priority \}/);
    expect(ISSUE_DETAIL_FIELDS).toMatch(/subTasks \{[^}]*\bid key title status\b/);
    expect(selects(ISSUE_DETAIL_FIELDS, "siblings"), "ISSUE_DETAIL_FIELDS selects siblings").toBe(false);
    expect(selects(ISSUE_DETAIL_FIELDS, "mergeOrder"), "ISSUE_DETAIL_FIELDS selects mergeOrder").toBe(false);
  });

  // The card reads the board's summary; the panel reads the detail query.
  it("still feeds the board card's merge keys from both queries", () => {
    const selects = (doc: string, field: string) => new RegExp(`\\b${field}\\b`).test(doc);
    for (const field of ["mergeAfter", "mergeBefore"]) {
      expect(selects(ISSUE_SUMMARY_FIELDS, field), `ISSUE_SUMMARY_FIELDS selects ${field}`).toBe(true);
      expect(selects(ISSUE_DETAIL_FIELDS, field), `ISSUE_DETAIL_FIELDS selects ${field}`).toBe(true);
    }
    expect(selects(ISSUE_SUMMARY_FIELDS, "siblings"), "the board list does not load siblings").toBe(false);
  });
});

// Done when 7: a sub-task's panel starts with "Part of <parent key> <parent title>" and has no Sub-tasks section.
describe("a sub-task's panel says what it is part of", () => {
  const asSubTask = () => issue({ key: "HUL-2", parent: { id: "p9", key: "HUL-9", title: "Ship the login page" }, subTasks: [] } as never);

  it("starts its main column with Part of, the parent's key and its real title", () => {
    setup(asSubTask());
    const main = document.querySelector(".tpage-main")!;
    const first = main.firstElementChild as HTMLElement;
    expect(first.getAttribute("aria-label")).toBe("Part of");
    expect(first.textContent).toMatch(/Part of\s*HUL-9\s*Ship the login page/);
  });

  it("opens the parent from that line", async () => {
    const { onOpen } = setup(asSubTask());
    await userEvent.click(within(screen.getByRole("navigation", { name: "Part of" })).getByRole("button"));
    expect(onOpen).toHaveBeenCalledWith("p9");
  });

  it("has no Sub-tasks section and no field to add one", () => {
    setup(asSubTask());
    expect(document.querySelector("[data-sub-task-add]")).toBeNull();
    expect(screen.queryByRole("combobox")).toBeNull();
    expect(screen.queryByText(/^Sub-tasks/)).toBeNull();
  });

  it("a task with no parent has no Part of line, and has the Sub-tasks section", () => {
    setup(issue({ parent: null, subTasks: [] } as never));
    expect(screen.queryByRole("navigation", { name: "Part of" })).toBeNull();
    expect(document.querySelector("[data-sub-task-add]")).not.toBeNull();
  });

  it("the Sub-tasks section sits under Artifacts", () => {
    setup(issue({ parent: null, subTasks: [] } as never));
    const field = document.querySelector("[data-sub-task-add]");
    expect(field, "the Sub-tasks section's field").not.toBeNull();
    const artifacts = screen.getByRole("region", { name: /^Artifacts/ });
    expect(artifacts.compareDocumentPosition(field!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

// A parent moved to Done while sub-tasks are open is not stopped; the toast says so.
describe("moving a parent", () => {
  const parent = () =>
    issue({
      key: "HUL-1",
      status: "todo",
      moves: ["backlog"],
      parent: null,
      subTasks: [
        { id: "s1", key: "HUL-2", title: "One", status: "in_progress", priority: "medium", assignee: null, currentRun: null },
        { id: "s2", key: "HUL-3", title: "Two", status: "todo", priority: "medium", assignee: null, currentRun: null },
      ],
    } as never);

  it("says where its sub-tasks left it when started ones kept it from the status asked for", async () => {
    api.moveIssue.mockResolvedValue({ id: "i1", status: "in_progress" });
    const { onSaved } = setup(parent());
    await userEvent.click(screen.getByRole("button", { name: "Status" }));
    await userEvent.click(screen.getByRole("option", { name: /backlog/i }));
    expect(api.moveIssue).toHaveBeenCalledWith("i1", "backlog");
    await waitFor(() =>
      expect(onSaved).toHaveBeenCalledWith("HUL-1 stays in progress: its sub-tasks that have started were left where they are"),
    );
  });

  it("says the sub-tasks moved when the parent reached the status asked for", async () => {
    api.moveIssue.mockResolvedValue({ id: "i1", status: "backlog" });
    const { onSaved } = setup(parent());
    await userEvent.click(screen.getByRole("button", { name: "Status" }));
    await userEvent.click(screen.getByRole("option", { name: /backlog/i }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith("HUL-1: sub-tasks moved to backlog"));
  });
});

describe("IssueDetail's queries", () => {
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

// Why a queued run waits is said once, in the agent's box; the Run row and
// the activity list only say it is queued.
describe("a task panel with a queued run", () => {
  const agents = [{ id: "a2", name: "Reviewer" }] as unknown as Agent[];
  const reason = "Needs 3.1 GB more memory to start";
  const detail = "Needs about 4.5 GB. 1.4 GB is left after the 2.5 GB reserve and running builds; the host has 6.7 GB free.";
  const queuedRun = {
    id: "r1",
    agentId: "a2",
    status: "queued",
    attempt: 1,
    adapter: "pi",
    flags: [],
    error: null,
    tokensIn: 0,
    tokensOut: 0,
    startedAt: null,
    finishedAt: null,
    createdAt: "2026-12-14T08:00:00Z",
    waitReason: reason,
    waitDetail: detail,
    waitUntil: null,
  };
  const show = () => {
    publishRunnerCapacity({
      running: 4,
      waiting: 1,
      freeMemoryBytes: 1_400_000_000,
      freeDiskBytes: 0,
      freeCpuCores: 0,
      maxRuns: 8,
      paused: 0,
      reportedAt: "2026-12-14T08:00:00Z",
    });
    setup(
      issue({ status: "in_progress", currentRun: queuedRun, runs: [queuedRun], runCount: 1 } as never),
      agents,
      vi.fn(),
    );
  };
  const runRow = () => {
    const term = Array.from(document.querySelectorAll("dt")).find((dt) => dt.textContent?.trim() === "Run");
    return term?.nextElementSibling as HTMLElement;
  };

  it("says the reason once, in the agent's box above Open live view", () => {
    show();
    const box = screen.getByRole("region", { name: "Agent" });
    const said = screen.getAllByText((_, element) => element?.children.length === 0 && (element.textContent ?? "").includes(reason));
    expect(said).toHaveLength(1);
    expect(box.contains(said[0])).toBe(true);
    const open = within(box).getByRole("button", { name: /Open live view/ });
    expect(said[0].compareDocumentPosition(open) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(document.body.textContent?.split(reason).length).toBe(2);
  });

  it("is fed the breakdown and the retry time by the task panel's query", () => {
    const current = ISSUE_DETAIL_FIELDS.match(/\n\s*currentRun \{([^}]*)\}/)?.[1] ?? "";
    expect(current).toMatch(/\bwaitDetail\b/);
    expect(current).toMatch(/\bwaitUntil\b/);
    const summary = ISSUE_SUMMARY_FIELDS.match(/\n\s*currentRun \{([^}]*)\}/)?.[1] ?? "";
    expect(summary).toMatch(/\bwaitUntil\b/);
  });

  it("shows only the Queued badge on the Run row", () => {
    show();
    expect(runRow().textContent?.trim()).toBe("Queued");
  });

  it("shows the run's row in the activity list as Queued with no reason", () => {
    show();
    const card = document.getElementById("run-r1") as HTMLElement;
    expect(card).toBeTruthy();
    expect(card.textContent).toContain("Queued");
    expect(card.textContent).not.toContain(reason);
    expect(card.textContent).not.toContain("Needs about");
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

// A sub-task's run in the parent's Activity opens the sub-task in the panel.
describe("IssueDetail's activity on a parent", () => {
  it("opens the sub-task from its key on a run card", async () => {
    const own = { runs: 0, failedRuns: 0, turns: 0, toolCalls: 0, tokens: 0, apiEquivalentUsd: 0, activeMinutes: 0 };
    const subRun = {
      id: "r-sub",
      issueId: "s1",
      agentId: "a1",
      status: "succeeded",
      attempt: 1,
      flags: [],
      tokensIn: 0,
      tokensOut: 0,
      createdAt: "2026-01-01T00:00:00Z",
      startedAt: "2026-01-01T00:00:00Z",
      finishedAt: "2026-01-01T00:01:00Z",
    };
    const { onOpen } = setup(
      issue({
        status: "in_progress",
        stats: own,
        subTasks: [{ id: "s1", key: "HUL-2", title: "Basket", status: "in_progress", priority: "medium", assignee: null, currentRun: null }],
        subTaskRuns: [subRun],
        effort: {
          total: { ...own, runs: 1, turns: 3 },
          tasks: [
            { issue: { id: "i1", key: "HUL-1", title: "A task", status: "in_progress" }, stats: own },
            { issue: { id: "s1", key: "HUL-2", title: "Basket", status: "in_progress" }, stats: { ...own, runs: 1, turns: 3 } },
          ],
        },
      } as unknown as Partial<Issue>),
    );
    const card = document.getElementById("run-r-sub") as HTMLElement;
    expect(card).not.toBeNull();
    await userEvent.click(within(card).getByRole("button", { name: "HUL-2" }));
    expect(onOpen).toHaveBeenCalledWith("s1");
  });
});

const artifact = (over: Partial<Artifact>): Artifact => ({
  id: "a1",
  projectId: "p1",
  milestoneId: null,
  issueId: "i1",
  title: "screenshot.png",
  createdAt: "2026-01-01T00:00:00Z",
  type: "file",
  content: "",
  files: [{ id: "f1", filename: "screenshot.png", mime: "image/png", size: 3 }],
  author: "Reza",
  authorIsAgent: false,
  updatedAt: "2026-01-01T00:00:00Z",
  ...over,
});

// The task panel shows a task's files once: in Artifacts, with no Files section beside it.
describe("the task panel's Artifacts section", () => {
  const upload = () => artifact({});
  const plan = () => artifact({ id: "plan1", title: "Plan", type: "plan", files: [], author: "Architect", authorIsAgent: true });

  it("is the one section of files, and there is no Files section", () => {
    setup(issue(), [], undefined, milestones, [upload()]);
    const section = screen.getByRole("region", { name: /^Artifacts/ });
    expect(section.textContent).toMatch(/Artifacts\s*·\s*1/);
    expect(screen.queryByText(/^Files/)).toBeNull();
    expect(screen.queryByRole("region", { name: /^Files/ })).toBeNull();
    expect(within(section).getAllByRole("listitem")).toHaveLength(1);
  });

  it("offers Add files and no New button or new-document dialog", async () => {
    setup(issue(), [], undefined, milestones, [upload()]);
    const section = screen.getByRole("region", { name: /^Artifacts/ });
    expect(within(section).getByRole("button", { name: /Add files/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^New$/ })).toBeNull();
    await userEvent.click(within(section).getByRole("button", { name: /Add files/ }));
    expect(screen.queryByRole("dialog", { name: /New artifact/ })).toBeNull();
  });

  it("lists an agent's plan and opens it", async () => {
    const { onOpenArtifact } = setup(issue(), [], undefined, milestones, [plan()]);
    const section = screen.getByRole("region", { name: /^Artifacts/ });
    await userEvent.click(within(section).getByRole("button", { name: /^Plan$/ }));
    expect(onOpenArtifact).toHaveBeenCalledWith("plan1");
  });

  it("shows the drop box while a file is dragged anywhere over the panel, and hides it after", () => {
    setup(issue(), [], undefined, milestones, [upload()]);
    const dropBox = () => screen.queryByText("Drop files here, or use Add files");
    expect(dropBox()).toBeNull();
    const panel = document.querySelector(".tpage")!;
    const title = document.querySelector(".tpage-title")!;
    fireEvent.dragEnter(title, { dataTransfer: { types: ["Files"], files: [] } });
    expect(dropBox()).not.toBeNull();
    fireEvent.dragLeave(panel, { dataTransfer: { types: ["Files"], files: [] }, relatedTarget: document.body });
    expect(dropBox()).toBeNull();
  });
});

// Done when 5: Accept on the task's card files the sub-tasks, and the panel shows them once the
// task it is handed is reloaded, with no reload of the app.
describe("accepting a proposed split from the task panel", () => {
  const question = {
    id: "q1",
    author: "Architect",
    authorType: "agent",
    body: "I propose splitting this task into 2 sub-tasks.",
    pinned: true,
    createdAt: "2026-12-08T10:00:00Z",
    mentions: [],
  };
  const split = {
    id: "sp1",
    reason: "The parts ship apart.",
    proposedBy: "Architect",
    createdAt: "2026-12-08T10:00:00Z",
    subTasks: [
      { position: 1, title: "Add the column", plan: "Add it.", repository: null, after: [] },
      { position: 2, title: "Document the column", plan: "Say so.", repository: null, after: [] },
    ],
    keeps: [],
    replaces: [],
    askedAgain: false,
    readsAnswers: true,
  };

  it("sends acceptSplit, asks for the task again, and the Sub-tasks section lists them", async () => {
    api.gql.mockImplementation(async (query: string) => {
      if (query.includes("splitProposal")) return { issue: { id: "i1", splitProposal: split } };
      if (query.includes("acceptSplit")) return { acceptSplit: { id: "i1", status: "in_progress" } };
      return {};
    });
    const blocked = issue({ status: "blocked", parent: null, subTasks: [], pinnedCommentId: "q1", comments: [question] } as never);
    const { onChanged } = setup(blocked);
    await userEvent.click(await screen.findByRole("button", { name: "Accept split" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalled());
    expect(api.gql.mock.calls.some(([query]) => String(query).includes("acceptSplit"))).toBe(true);

    const filed = issue({
      status: "in_progress",
      parent: null,
      pinnedCommentId: null,
      comments: [question],
      subTasks: [
        { id: "s1", key: "EX-4", title: "Add the column", status: "todo", priority: "medium", assignee: null, currentRun: null },
        { id: "s2", key: "EX-5", title: "Document the column", status: "todo", priority: "medium", assignee: null, currentRun: null },
      ],
    } as never);
    cleanup();
    setup(filed);
    expect(screen.getByText("Add the column")).toBeTruthy();
    expect(screen.getByText("Document the column")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Accept split" })).toBeNull();
  });
});

// Contract (plan T2, Done when 1, 2 and 5): the panel of a parent blocked by its
// sub-tasks names every blocked sub-task, each opening that task, and shows no
// Resume and nothing about turns or workflow moves. The queries ask the server
// whether a Blocked is the sub-tasks' doing.
describe("the panel of a parent blocked by its sub-tasks", () => {
  const subTasks = [
    { id: "s0", key: "HUL-190", title: "Cart", status: "done", priority: "medium", assignee: null, currentRun: null },
    { id: "s1", key: "HUL-192", title: "Basket", status: "blocked", priority: "medium", assignee: null, currentRun: null },
    { id: "s2", key: "HUL-195", title: "Receipt", status: "blocked", priority: "medium", assignee: null, currentRun: null },
  ];
  const parent = (over: Partial<Issue> = {}) =>
    issue({ key: "HUL-101", status: "blocked", moves: [], subTasks, subTaskRuns: [], waitsOnSubTasks: true, ...over } as unknown as Partial<Issue>);

  it("names every blocked sub-task, and each opens that task", async () => {
    const { onOpen } = setup(parent());
    const card = screen.getByRole("region", { name: "Why the task is blocked" });
    expect(within(card).getByText("Waiting on its sub-tasks")).toBeTruthy();
    expect((card.textContent ?? "").replace(/\s+/g, " ")).toContain("HUL-192 and HUL-195 are blocked.");
    await userEvent.click(within(card).getByRole("button", { name: "HUL-192" }));
    expect(onOpen).toHaveBeenCalledWith("s1");
    await userEvent.click(within(card).getByRole("button", { name: "HUL-195" }));
    expect(onOpen).toHaveBeenCalledWith("s2");
  });

  it("shows no Resume and no text about turns or workflow moves", () => {
    setup(parent());
    expect(screen.queryByRole("button", { name: /resume/i })).toBeNull();
    expect(screen.queryByText("This task is blocked")).toBeNull();
    expect(document.body.innerHTML).not.toMatch(/Resuming sends|fresh count of turns|declares no moves/);
  });

  it("a blocked task without sub-tasks still shows the ordinary card and Resume", () => {
    setup(issue({ status: "blocked", moves: [], waitsOnSubTasks: false } as unknown as Partial<Issue>));
    expect(screen.getByText("This task is blocked")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(screen.queryByText("Waiting on its sub-tasks")).toBeNull();
  });

  it("asks for waitsOnSubTasks in the panel's and the lists' queries", () => {
    expect(ISSUE_DETAIL_FIELDS).toMatch(/\bwaitsOnSubTasks\b/);
    expect(ISSUE_SUMMARY_FIELDS).toMatch(/\bwaitsOnSubTasks\b/);
  });
});
