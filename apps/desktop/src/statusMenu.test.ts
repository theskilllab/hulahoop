/**
 * The menu bar status: the summary the page hands the shell (icon state,
 * label and rows), where a click on a row leads, and that an unchanged summary
 * is not sent twice.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, CostReport, IssueSummary, Milestone, RecentRun } from "./api";
import {
  DISCONNECTED_STATUS,
  forgetSentStatus,
  statusSummary,
  statusTarget,
  syncStatusMenu,
  type StatusSummary,
} from "./statusMenu";

const TODAY = new Date(2026, 11, 15);

let clock = 0;
const issue = (number: number, status: string, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({
    id: `t${number}`,
    key: `HUL-${number}`,
    number,
    title: `Task ${number}`,
    status,
    pinnedComment: null,
    assignee: null,
    updatedAt: new Date(Date.UTC(2026, 11, 1, 0, clock++)).toISOString(),
    ...over,
  }) as IssueSummary;

const question = (number: number) =>
  issue(number, "blocked", {
    pinnedComment: { id: `c${number}`, author: "Architect", authorType: "agent", body: "?", pinned: true, createdAt: "" },
  } as Partial<IssueSummary>);

const agent = (id: string, name: string): Agent =>
  ({ id, name, adapter: "pi", model: "m", connector: null, agentsMd: "", skills: [] }) as Agent;

const run = (id: string, issueId: string, agentId: string, startedAt: string, status = "running"): RecentRun => ({
  id,
  issueId,
  agentId,
  status,
  adapter: "pi",
  model: "m",
  attempt: 1,
  tokensIn: 0,
  tokensOut: 0,
  error: null,
  startedAt,
  finishedAt: null,
});

const milestone = (id: string, targetDate: string | null, status = "open"): Milestone => ({
  id,
  projectId: null,
  title: id,
  body: "",
  status,
  targetDate,
  createdAt: "",
});

const totals = (equivalentUsd: number, tokensIn = 0, tokensOut = 0) => ({ equivalentUsd, tokensIn, tokensOut });

const report = (over: {
  spent?: number;
  budget?: number | null;
  elapsed?: number;
  total?: number;
  plans?: CostReport["plans"];
  usage?: { label: string; tokensIn: number; tokensOut: number }[];
} = {}): CostReport =>
  ({
    period: "mtd",
    month: totals(over.spent ?? 12.5),
    planUsage: (over.usage ?? []).map((row) => ({ ...totals(0, row.tokensIn, row.tokensOut), label: row.label })),
    monthElapsedDays: over.elapsed ?? 15,
    monthTotalDays: over.total ?? 30,
    settings: { apiBudgetUsd: over.budget === undefined ? 100 : over.budget, successTargetPercent: null },
    plans: over.plans ?? [],
  }) as unknown as CostReport;

const AGENTS = [agent("a1", "Developer"), agent("a2", "Reviewer"), agent("a3", "Architect"), agent("a4", "Tester"), agent("a5", "Lumi")];

function summarize(over: {
  issues?: IssueSummary[];
  runs?: RecentRun[];
  agents?: Agent[];
  milestones?: Milestone[];
  report?: CostReport | null;
} = {}): StatusSummary {
  return statusSummary({
    issues: over.issues ?? [],
    runs: over.runs ?? [],
    agents: over.agents ?? AGENTS,
    milestones: over.milestones ?? [],
    report: over.report === undefined ? null : over.report,
    today: TODAY,
  });
}

const section = (summary: StatusSummary, heading: RegExp) => summary.sections.find((entry) => heading.test(entry.heading));
const labels = (summary: StatusSummary, heading: RegExp) => section(summary, heading)?.rows.map((row) => row.label);

describe("the icon state and label", () => {
  it("is idle and says nothing is running when nothing runs or waits", () => {
    const summary = summarize({ issues: [issue(1, "todo"), issue(2, "in_progress")] });
    expect(summary.state).toBe("idle");
    expect(summary.label).toBe("Hulahoop: nothing running");
  });

  it("is running when a run is in progress", () => {
    const summary = summarize({
      issues: [issue(1, "in_progress"), issue(2, "in_progress"), issue(3, "in_progress")],
      runs: [
        run("r1", "t1", "a1", "2026-12-15T09:00:00Z"),
        run("r2", "t2", "a2", "2026-12-15T09:01:00Z"),
        run("r3", "t3", "a3", "2026-12-15T09:02:00Z"),
        run("r4", "t1", "a4", "2026-12-14T09:00:00Z", "succeeded"),
      ],
    });
    expect(summary.state).toBe("running");
    expect(summary.label).toBe("Hulahoop: 3 running");
  });

  it("is waiting when a task waits on a person", () => {
    const summary = summarize({ issues: [question(1), issue(2, "in_review")] });
    expect(summary.state).toBe("waiting");
    expect(summary.label).toBe("Hulahoop: 2 waiting on you");
  });

  it("lets waiting beat running and names both counts", () => {
    const summary = summarize({
      issues: [issue(1, "in_review"), issue(2, "in_progress"), issue(3, "in_progress")],
      runs: [run("r1", "t2", "a1", "2026-12-15T09:00:00Z"), run("r2", "t3", "a2", "2026-12-15T09:01:00Z")],
    });
    expect(summary.state).toBe("waiting");
    expect(summary.label).toBe("Hulahoop: 1 waiting on you, 2 running");
  });

  it("has a disconnected summary with only the actions", () => {
    expect(DISCONNECTED_STATUS).toEqual({ state: "idle", label: "Hulahoop: not connected", sections: [] });
  });
});

describe("the Running section", () => {
  it("shows Nothing running, greyed out, when nothing runs", () => {
    const summary = summarize();
    const running = section(summary, /^Running/)!;
    expect(running.heading).toBe("Running · 0");
    expect(running.rows).toEqual([{ id: null, label: "Nothing running" }]);
  });

  it("lists runs newest first as key · agent · Working, linking to the agent", () => {
    const summary = summarize({
      issues: [issue(12, "in_progress"), issue(13, "in_progress")],
      runs: [run("r1", "t12", "a1", "2026-12-15T09:00:00Z"), run("r2", "t13", "a2", "2026-12-15T10:00:00Z")],
    });
    const running = section(summary, /^Running/)!;
    expect(running.heading).toBe("Running · 2");
    expect(running.rows).toEqual([
      { id: "status.agent:a2", label: "HUL-13 · Reviewer · Working" },
      { id: "status.agent:a1", label: "HUL-12 · Developer · Working" },
    ]);
  });

  it("names a task or agent it cannot find as Task or Agent", () => {
    const summary = summarize({ runs: [run("r1", "missing", "nobody", "2026-12-15T09:00:00Z")] });
    expect(labels(summary, /^Running/)).toEqual(["Task · Agent · Working"]);
  });

  it("shows the newest three and then N more, which opens Agents", () => {
    const runs = [1, 2, 3, 4, 5].map((n) => run(`r${n}`, `t${n}`, `a${n}`, `2026-12-15T0${n}:00:00Z`));
    const issues = [1, 2, 3, 4, 5].map((n) => issue(n, "in_progress"));
    const running = section(summarize({ issues, runs }), /^Running/)!;
    expect(running.heading).toBe("Running · 5");
    expect(running.rows).toEqual([
      { id: "status.agent:a5", label: "HUL-5 · Lumi · Working" },
      { id: "status.agent:a4", label: "HUL-4 · Tester · Working" },
      { id: "status.agent:a3", label: "HUL-3 · Architect · Working" },
      { id: "status.go.agents", label: "2 more" },
    ]);
  });

  it("shows exactly three without an N more row", () => {
    const runs = [1, 2, 3].map((n) => run(`r${n}`, `t${n}`, `a${n}`, `2026-12-15T0${n}:00:00Z`));
    const rows = section(summarize({ runs }), /^Running/)!.rows;
    expect(rows).toHaveLength(3);
    expect(rows.some((row) => /more$/.test(row.label))).toBe(false);
  });
});

describe("the Waiting on you section", () => {
  it("shows All clear, greyed out, when nothing waits", () => {
    const waiting = section(summarize({ issues: [issue(1, "todo")] }), /^Waiting on you/)!;
    expect(waiting.heading).toBe("Waiting on you · 0");
    expect(waiting.rows).toEqual([{ id: null, label: "All clear" }]);
  });

  it("lists questions, then stopped tasks, then reviews, in the Inbox's words", () => {
    const summary = summarize({ issues: [issue(5, "in_review"), issue(7, "blocked"), question(9)] });
    const waiting = section(summary, /^Waiting on you/)!;
    expect(waiting.heading).toBe("Waiting on you · 3");
    expect(waiting.rows).toEqual([
      { id: "status.task:t9", label: "HUL-9 · needs an answer" },
      { id: "status.task:t7", label: "HUL-7 · stopped" },
      { id: "status.task:t5", label: "HUL-5 · waiting for you" },
    ]);
  });

  it("shows the first three and then N more, which opens the Inbox", () => {
    const issues = [issue(1, "in_review"), issue(2, "in_review"), question(3), issue(4, "blocked"), issue(5, "in_review")];
    const waiting = section(summarize({ issues }), /^Waiting on you/)!;
    expect(waiting.heading).toBe("Waiting on you · 5");
    expect(waiting.rows).toEqual([
      { id: "status.task:t3", label: "HUL-3 · needs an answer" },
      { id: "status.task:t4", label: "HUL-4 · stopped" },
      { id: "status.task:t1", label: "HUL-1 · waiting for you" },
      { id: "status.go.inbox", label: "2 more" },
    ]);
  });
});

describe("the Spend section", () => {
  it("is left out until the month's report is loaded", () => {
    const summary = summarize({ report: null });
    expect(section(summary, /^Spend/)).toBeUndefined();
    expect(summary.sections.map((entry) => entry.heading)).toEqual(["Running · 0", "Waiting on you · 0"]);
  });

  it("comes after Running and Waiting on you", () => {
    const headings = summarize({ report: report() }).sections.map((entry) => entry.heading);
    expect(headings).toEqual(["Running · 0", "Waiting on you · 0", "Spend"]);
  });

  it("shows the month's spend against the budget, linking to Cost control", () => {
    // 12.50 over 15 of 30 days projects 25.00, under the 100.00 budget.
    const rows = section(summarize({ report: report({ spent: 12.5, budget: 100 }) }), /^Spend/)!.rows;
    expect(rows).toEqual([{ id: "status.go.cost", label: "API spend this month: $12.50 of $100.00" }]);
  });

  it("adds over pace when the projected month is above the budget", () => {
    // 60 over 15 of 30 days projects 120, above the 100 budget, though 60 is not.
    const rows = labels(summarize({ report: report({ spent: 60, budget: 100 }) }), /^Spend/);
    expect(rows).toEqual(["API spend this month: $60.00 of $100.00, over pace"]);
  });

  it("shows the spend alone without a budget", () => {
    const rows = labels(summarize({ report: report({ spent: 60, budget: null }) }), /^Spend/);
    expect(rows).toEqual(["API spend this month: $60.00"]);
  });

  it("shows a plan at 85% of its allowance and hides one at 84%", () => {
    const summary = summarize({
      report: report({
        plans: [
          { connectorId: "claude-sub", label: "Claude Max", monthlyFeeUsd: 200, allowanceTokens: 1000 },
          { connectorId: "opencode-go", label: "OpenCode Go", monthlyFeeUsd: 10, allowanceTokens: 1000 },
        ],
        usage: [
          { label: "claude-sub", tokensIn: 600, tokensOut: 250 },
          { label: "opencode-go", tokensIn: 800, tokensOut: 40 },
        ],
      }),
    });
    expect(section(summary, /^Spend/)!.rows.slice(1)).toEqual([{ id: "status.go.cost", label: "Claude Max: 85% of allowance" }]);
  });

  it("rounds the plan's share as Cost control does", () => {
    const summary = summarize({
      report: report({
        plans: [{ connectorId: "pi", label: "Pi plan", monthlyFeeUsd: 20, allowanceTokens: 1000 }],
        usage: [{ label: "pi", tokensIn: 869, tokensOut: 0 }],
      }),
    });
    expect(labels(summary, /^Spend/)!.slice(1)).toEqual(["Pi plan: 87% of allowance"]);
  });

  it("hides a plan without an allowance, or with none used", () => {
    const summary = summarize({
      report: report({
        plans: [
          { connectorId: "claude-sub", label: "Claude Max", monthlyFeeUsd: 200, allowanceTokens: null },
          { connectorId: "pi", label: "Pi plan", monthlyFeeUsd: 20, allowanceTokens: 0 },
          { connectorId: "opencode-go", label: "OpenCode Go", monthlyFeeUsd: 10, allowanceTokens: 1000 },
        ],
        usage: [
          { label: "claude-sub", tokensIn: 5000, tokensOut: 0 },
          { label: "pi", tokensIn: 5000, tokensOut: 0 },
        ],
      }),
    });
    expect(labels(summary, /^Spend/)).toEqual(["API spend this month: $12.50 of $100.00"]);
  });

  it("counts open milestones whose date has passed, linking to Milestones", () => {
    const summary = summarize({
      report: report(),
      milestones: [
        milestone("late", "2026-12-14"),
        milestone("later", "2026-11-01"),
        milestone("today", "2026-12-15"),
        milestone("soon", "2026-12-20"),
        milestone("undated", null),
        milestone("closed", "2026-11-01", "closed"),
      ],
    });
    expect(section(summary, /^Spend/)!.rows.at(-1)).toEqual({ id: "status.go.milestones", label: "Overdue milestones: 2" });
  });

  it("leaves out the overdue row when none are overdue", () => {
    const summary = summarize({ report: report(), milestones: [milestone("today", "2026-12-15"), milestone("closed", "2026-01-01", "closed")] });
    expect(labels(summary, /^Spend/)!.some((label) => label.startsWith("Overdue milestones"))).toBe(false);
  });
});

describe("statusTarget", () => {
  it("maps every status id to where it leads", () => {
    expect(statusTarget("status.new_task")).toEqual({ kind: "new_task" });
    expect(statusTarget("status.lumi")).toEqual({ kind: "lumi" });
    expect(statusTarget("status.go.agents")).toEqual({ kind: "view", name: "agents" });
    expect(statusTarget("status.go.inbox")).toEqual({ kind: "view", name: "inbox" });
    expect(statusTarget("status.go.cost")).toEqual({ kind: "view", name: "cost" });
    expect(statusTarget("status.go.milestones")).toEqual({ kind: "view", name: "milestones" });
    expect(statusTarget("status.task:0193-abc")).toEqual({ kind: "issue", id: "0193-abc" });
    expect(statusTarget("status.agent:0193-def")).toEqual({ kind: "agent", id: "0193-def" });
  });

  it("is null for anything else", () => {
    for (const id of ["new.task", "go.inbox", "view.lumi", "theme:latte", "status.open", "status.quit", "status.go.nowhere", "status.unknown"]) {
      expect(statusTarget(id), id).toBeNull();
    }
  });
});

describe("syncStatusMenu", () => {
  type Bridge = { invoke: ReturnType<typeof vi.fn> };
  const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };
  const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
  const sent = (bridge: Bridge) => bridge.invoke.mock.calls.filter(([command]) => command === "set_status");

  const one: StatusSummary = { state: "running", label: "Hulahoop: 1 running", sections: [] };
  const two: StatusSummary = { state: "idle", label: "Hulahoop: nothing running", sections: [] };

  beforeEach(() => {
    forgetSentStatus();
    delete shellWindow.__TAURI_INTERNALS__;
  });
  afterEach(() => {
    delete shellWindow.__TAURI_INTERNALS__;
  });

  it("does nothing without a shell", async () => {
    expect(() => syncStatusMenu(one)).not.toThrow();
    await flush();
  });

  it("sends a summary once while it stays equal, and again after a change", async () => {
    const bridge: Bridge = { invoke: vi.fn().mockResolvedValue(null) };
    shellWindow.__TAURI_INTERNALS__ = bridge;
    syncStatusMenu(one);
    await flush();
    syncStatusMenu({ ...one, sections: [] });
    await flush();
    expect(sent(bridge)).toEqual([["set_status", { summary: one }]]);

    syncStatusMenu(two);
    await flush();
    expect(sent(bridge)).toEqual([
      ["set_status", { summary: one }],
      ["set_status", { summary: two }],
    ]);
  });

  it("swallows a refusal and sends the same summary again next time", async () => {
    const bridge: Bridge = { invoke: vi.fn().mockRejectedValueOnce(new Error("unknown command")).mockResolvedValue(null) };
    shellWindow.__TAURI_INTERNALS__ = bridge;
    syncStatusMenu(one);
    await flush();
    syncStatusMenu(one);
    await flush();
    expect(sent(bridge)).toHaveLength(2);
  });
});
