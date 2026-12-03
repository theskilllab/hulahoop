import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Agent, CostCohort, CostReport, CostTotals } from "../api";

const api = vi.hoisted(() => ({
  loadCostReport: vi.fn(),
  saveCostPlan: vi.fn(),
  saveCostSettings: vi.fn(),
}));

vi.mock("../api", () => api);

import Cost from "./Cost";

const zero: CostTotals = {
  runs: 0, succeeded: 0, failed: 0, cancelled: 0, tokensIn: 0, tokensOut: 0, cacheRead: 0,
  cacheWrite: 0, knownCostRuns: 0, equivalentUsd: 0, knownCashRuns: 0, cashUsd: 0,
  activeRuns: 0, activeMinutes: 0, knownTurnRuns: 0, turns: 0, knownToolRuns: 0, tools: 0,
};

const cohort: CostCohort = {
  tasks: 0, runs: 0, failedRuns: 0, succeededRuns: 0, tokensIn: 0, tokensOut: 0, activeRuns: 0,
  activeMinutes: 0, knownCostRuns: 0, equivalentUsd: 0, knownTurnRuns: 0, turns: 0, knownToolRuns: 0, tools: 0,
};

// `tokensIn` already holds the cached input, so the screen must not add it again.
const report = {
  period: "30d",
  start: "2026-04-01T00:00:00Z",
  end: "2026-04-02T00:00:00Z",
  priorStart: "2026-03-01T00:00:00Z",
  current: zero,
  previous: zero,
  tasks: cohort,
  priorTasks: cohort,
  modelTasks: [],
  pairs: [],
  month: zero,
  planUsage: [{ ...zero, label: "claude-sub", tokensIn: 1_000, tokensOut: 50, cacheRead: 900, cacheWrite: 40, equivalentUsd: 12 }],
  monthElapsedDays: 1,
  monthTotalDays: 30,
  unsuccessfulTasks: 0,
  daily: [],
  dailyModels: [],
  agents: [],
  models: [],
  failureReasons: [],
  failures: [],
  settings: { apiBudgetUsd: null, successTargetPercent: null },
  plans: [{ connectorId: "claude-sub", label: "Claude Max", monthlyFeeUsd: 100, allowanceTokens: null }],
} as unknown as CostReport;

const agent = (id: string, name: string, model: string) => ({ id, name, model }) as unknown as Agent;
const agents = [agent("a1", "Builder", "sonnet"), agent("a2", "Reviewer", "opus")];

// Two models ran on one day; one subscription run and one API run, both priced.
const busy = {
  ...report,
  current: { ...zero, runs: 3, succeeded: 2, failed: 1, knownCostRuns: 3, equivalentUsd: 6, knownCashRuns: 1, cashUsd: 1, tokensIn: 3_000, tokensOut: 300, activeRuns: 3, activeMinutes: 30 },
  tasks: { ...cohort, tasks: 2, runs: 3, succeededRuns: 2, failedRuns: 1, knownCostRuns: 3, equivalentUsd: 6, tokensIn: 3_000, tokensOut: 300, activeRuns: 3, activeMinutes: 30, knownTurnRuns: 3, turns: 30, knownToolRuns: 3, tools: 60 },
  month: { ...zero, runs: 3, knownCostRuns: 3, equivalentUsd: 6, knownCashRuns: 1, cashUsd: 1 },
  modelTasks: [
    { ...cohort, label: "opus", tasks: 1, runs: 1, succeededRuns: 1, knownCostRuns: 1, equivalentUsd: 4, tokensIn: 1_000, tokensOut: 100 },
    { ...cohort, label: "sonnet", tasks: 2, runs: 2, succeededRuns: 1, failedRuns: 1, knownCostRuns: 2, equivalentUsd: 2, tokensIn: 2_000, tokensOut: 200 },
  ],
  pairs: [{ agentId: "a1", model: "sonnet" }, { agentId: "a2", model: "opus" }, { agentId: "a2", model: "sonnet" }],
  daily: [{ ...zero, label: "2026-04-01", runs: 3, failed: 1, knownCostRuns: 3, equivalentUsd: 6 }],
  dailyModels: [
    { ...zero, day: "2026-04-01", model: "opus", runs: 1, knownCostRuns: 1, equivalentUsd: 4, tokensIn: 1_000, tokensOut: 100 },
    { ...zero, day: "2026-04-01", model: "sonnet", runs: 2, failed: 1, knownCostRuns: 2, equivalentUsd: 2, tokensIn: 2_000, tokensOut: 200 },
  ],
  models: [{ ...zero, label: "opus", runs: 1, succeeded: 1 }, { ...zero, label: "sonnet", runs: 2, succeeded: 1, failed: 1 }],
  settings: { apiBudgetUsd: 60, successTargetPercent: 80 },
} as unknown as CostReport;

const tile = (label: string) => screen.getByText(label, { selector: ".cost-tile .label" }).closest(".cost-tile") as HTMLElement;
const choose = async (filter: string, option: RegExp) => {
  await userEvent.click(screen.getByRole("button", { name: filter }));
  await userEvent.click(screen.getByRole("option", { name: option }));
};
const offered = async (filter: string) => {
  await userEvent.click(screen.getByRole("button", { name: filter }));
  const names = within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent);
  await userEvent.keyboard("{Escape}");
  return names;
};

afterEach(() => { cleanup(); vi.clearAllMocks(); });

describe("Cost", () => {
  it("is a filling screen, so the header stays put and the body scrolls", async () => {
    api.loadCostReport.mockResolvedValue(report);
    const view = render(<Cost workspaceId="w" agents={[]} onOpen={() => {}} />);
    await screen.findByText(/1,050 tokens used/);
    const section = view.container.querySelector("section.cost-control") as HTMLElement;
    expect(section.classList.contains("screen")).toBe(true);
    expect(section.classList.contains("fill")).toBe(true);
  });

  it("shows plan usage as input plus output without counting cached input twice", async () => {
    api.loadCostReport.mockResolvedValue(report);
    render(<Cost workspaceId="w" agents={[]} onOpen={() => {}} />);
    expect(await screen.findByText(/1,050 tokens used/)).toBeTruthy();
  });

  it("counts every cost at API rates, with a plan only as a reference", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    // $6 at API rates, though only $1 of it was billed.
    expect((await screen.findByText("Cost / period")).closest(".cost-tile")?.textContent).toContain("$6.00");
    expect(screen.getByText("$6.00 / $60.00")).toBeTruthy();
    expect(screen.getByRole("meter", { name: "Monthly budget used" }).getAttribute("aria-valuenow")).toBe("10");
    expect(screen.getByText(/Claude Max: \$100\.00\/mo .* \$12\.00 at API rates/)).toBeTruthy();
    expect(screen.queryByText(/cash/i)).toBeNull();
  });

  it("shows the six task measures and not the completed-task ones", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    await screen.findByText("Agent time / task");
    expect(tile("Agent time / task").textContent).toContain("15m");
    expect(tile("Agent time / run").textContent).toContain("10m");
    expect(tile("Cost / task").textContent).toContain("$3.00");
    expect(tile("Cost / run").textContent).toContain("$2.00");
    expect(tile("Model turns / task").textContent).toContain("15");
    expect(tile("Tool calls / task").textContent).toContain("30");
    expect(screen.queryByText("Completed tasks")).toBeNull();
    expect(screen.queryByText("Time / completed task")).toBeNull();
  });

  it("switches the per-task and per-run measures to tokens", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    await screen.findByText("Cost / task");
    await userEvent.click(screen.getByRole("button", { name: "Tokens" }));
    expect(tile("Tokens / task").textContent).toContain("1.7k");
    expect(tile("Tokens / run").textContent).toContain("1.1k");
    expect(screen.getByText("Tokens per merged task")).toBeTruthy();
  });

  it("offers a three-day range and asks the server for it", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    await screen.findByText("Cost / task");
    await choose("Date range", /Last 3 days/);
    await waitFor(() => expect(api.loadCostReport).toHaveBeenLastCalledWith("w", "3d", null, null));
  });

  it("searches the filters and narrows each one by the other", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    await screen.findByText("Cost / task");
    expect(document.querySelector(".cost-control select.cost-agent")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Agent" }));
    expect(document.querySelector(".sel-pop input")).toBeTruthy();
    await userEvent.keyboard("{Escape}");

    // The Builder has only ever run on sonnet.
    await choose("Agent", /Builder/);
    await waitFor(() => expect(api.loadCostReport).toHaveBeenLastCalledWith("w", "30d", "a1", null));
    expect(await offered("Model")).toEqual(["All models", "sonnet"]);

    // Only the Reviewer has run on opus.
    await choose("Agent", /All agents/);
    await choose("Model", /opus/);
    expect(await offered("Agent")).toEqual(["All agents", "Reviewer"]);
  });

  it("says each model's value for a day on hover and on click", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    await screen.findByText("Cost / task");
    const [usage, failures] = screen.getAllByRole("button", { name: /^2026-04-01:/ });
    fireEvent.mouseEnter(usage);
    const tip = screen.getByRole("status");
    expect(tip.textContent).toContain("opus$4.00");
    expect(tip.textContent).toContain("sonnet$2.00");
    expect(tip.textContent).toContain("Total$6.00");
    fireEvent.mouseLeave(usage);
    expect(screen.queryByRole("status")).toBeNull();
    fireEvent.click(failures);
    expect(screen.getByRole("status").textContent).toContain("sonnet1");
  });

  it("plots each model with numbered axes and says a dot's values", async () => {
    api.loadCostReport.mockResolvedValue(busy);
    render(<Cost workspaceId="w" agents={agents} onOpen={() => {}} />);
    await screen.findByText("Cost / task");
    const chart = screen.getByRole("group", { name: /Success rate against cost per merged task/ });
    expect(chart.textContent).toContain("Cost per merged task");
    expect(chart.textContent).toContain("100%");
    expect(chart.textContent).toContain("Target 80%");
    expect(chart.textContent).toContain("$5.00");
    const dot = screen.getByRole("img", { name: /^sonnet: Run success 50%/ });
    fireEvent.mouseEnter(dot);
    const tip = screen.getByRole("status").textContent;
    expect(tip).toContain("Run success50%");
    expect(tip).toContain("Cost / task$1.00");
    expect(tip).toContain("Tokens / task1.1k");
  });
});
