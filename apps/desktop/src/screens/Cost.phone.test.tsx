/** Cost at a phone's width renders every section the Mac renders, from the same report. */
import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CostCohort, CostReport, CostTotals } from "../api";

const api = vi.hoisted(() => ({ loadCostReport: vi.fn(), saveCostPlan: vi.fn(), saveCostSettings: vi.fn() }));
vi.mock("../api", () => api);

import { atPhoneWidth, resetWidth } from "../test/device";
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
const report = {
  period: "30d", start: "2026-04-01T00:00:00Z", end: "2026-04-02T00:00:00Z", priorStart: "2026-03-01T00:00:00Z",
  current: { ...zero, runs: 3, succeeded: 2, failed: 1, knownCostRuns: 3, equivalentUsd: 6, tokensIn: 3_000, tokensOut: 300 },
  previous: zero, tasks: cohort, priorTasks: cohort, modelTasks: [], pairs: [], month: zero,
  planUsage: [{ ...zero, label: "claude-sub", tokensIn: 1_000, tokensOut: 50, equivalentUsd: 12 }],
  monthElapsedDays: 1, monthTotalDays: 30, unsuccessfulTasks: 0, daily: [], dailyModels: [],
  agents: [], models: [], failureReasons: [], failures: [],
  settings: { apiBudgetUsd: 50, successTargetPercent: 80 },
  plans: [{ connectorId: "claude-sub", label: "Claude Max", monthlyFeeUsd: 100, allowanceTokens: null }],
} as unknown as CostReport;

const SECTIONS = [
  /^Task efficiency$/,
  /^Spend & reliability$/,
  /per day, by model$/,
  /^Agents/,
  /^Models/,
  /^Model trade-offs$/,
  /^Failures$/,
  /^Budget & plans$/,
];

async function headings() {
  render(<Cost workspaceId="w" agents={[]} onOpen={() => {}} />);
  await screen.findByRole("heading", { name: "Task efficiency" });
  const body = document.querySelector(".cost-body") as HTMLElement;
  return within(body).getAllByRole("heading", { level: 2 }).map((heading) => heading.textContent ?? "");
}

beforeEach(() => api.loadCostReport.mockResolvedValue(report));
afterEach(() => resetWidth());

describe("Cost on a phone", () => {
  it("renders every section the Mac renders, in the same order", async () => {
    const mac = await headings();
    cleanup();
    atPhoneWidth();
    const phone = await headings();
    expect(phone).toEqual(mac);
    for (const section of SECTIONS) expect(phone.some((text) => section.test(text)), String(section)).toBe(true);
  });

  it("keeps the filters and the budget editing", async () => {
    atPhoneWidth();
    render(<Cost workspaceId="w" agents={[]} onOpen={() => {}} />);
    await screen.findByRole("heading", { name: "Task efficiency" });
    expect(screen.getByRole("button", { name: /Date range/ })).toBeTruthy();
    expect(screen.getByRole("group", { name: "Usage measure" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Edit targets" })).toBeTruthy();
  });
});
