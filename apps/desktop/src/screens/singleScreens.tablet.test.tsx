/**
 * The screens that stay single on a tablet (iPad plan piece 3): Projects,
 * Activity, Connectors, Workflow and Cost control have no detail of their own,
 * so at 820 under the mobile shell none of them draws a detail pane or its
 * close button.
 */
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { CostReport, WorkflowDoc, Workspace } from "../api";

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  loadRecentRuns: vi.fn(),
  loadConnections: vi.fn(),
  loadGithubInstallations: vi.fn(),
  loadWorkflow: vi.fn(),
  saveWorkflow: vi.fn(),
  loadCostReport: vi.fn(),
}));
vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import { atTablet, leaveTablet } from "../test/tablet";
import { Connectors } from "./Connectors";
import Cost from "./Cost";
import { Activity, Projects } from "./Misc";
import Workflow from "./Workflow";

const workspace: Workspace = {
  id: "w1",
  name: "Acme",
  slug: "acme",
  defaultPrefix: "HUL",
  lumiHarness: null,
  lumiModel: null,
  timeZone: null,
};

const workflow: WorkflowDoc = { source: "# Workflows\n", updatedAt: null, errors: [], sections: [] };

const zero = {
  runs: 0, succeeded: 0, failed: 0, cancelled: 0, tokensIn: 0, tokensOut: 0, cacheRead: 0,
  cacheWrite: 0, knownCostRuns: 0, equivalentUsd: 0, knownCashRuns: 0, cashUsd: 0,
  activeRuns: 0, activeMinutes: 0, knownTurnRuns: 0, turns: 0, knownToolRuns: 0, tools: 0,
};
const cohort = {
  tasks: 0, runs: 0, failedRuns: 0, succeededRuns: 0, tokensIn: 0, tokensOut: 0, activeRuns: 0,
  activeMinutes: 0, knownCostRuns: 0, equivalentUsd: 0, knownTurnRuns: 0, turns: 0, knownToolRuns: 0, tools: 0,
};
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
  planUsage: [],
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
  plans: [],
} as unknown as CostReport;

// jsdom has <dialog> but not its modal methods.
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  // ProseMirror measures the caret; jsdom has no layout.
  const noRects = () => [] as unknown as DOMRectList;
  Range.prototype.getClientRects = noRects;
  Range.prototype.getBoundingClientRect = () => new DOMRect();
  Element.prototype.getClientRects = noRects;
});

beforeEach(async () => {
  api.gql.mockResolvedValue({});
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadConnections.mockResolvedValue([]);
  api.loadGithubInstallations.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(workflow);
  api.loadCostReport.mockResolvedValue(report);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  await atTablet();
});
afterEach(() => {
  leaveTablet();
  vi.unstubAllGlobals();
  localStorage.clear();
});

function expectNoPane() {
  expect(document.querySelector(".detail-pane")).toBeNull();
  expect(screen.queryAllByRole("button", { name: /^Close .* detail$/ })).toHaveLength(0);
}

describe("screens with no detail stay single on a tablet", () => {
  it("Projects", async () => {
    const view = render(
      <Projects
        projects={[]}
        issues={[]}
        milestones={[]}
        workspace={workspace}
        onChanged={async () => {}}
        onOpenTasks={() => {}}
      />,
    );
    expect(view.container.firstChild).toBeTruthy();
    expectNoPane();
  });

  it("Activity", async () => {
    const view = render(<Activity runners={[]} issues={[]} agents={[]} onOpen={() => {}} />);
    expect(view.container.firstChild).toBeTruthy();
    expectNoPane();
  });

  it("Connectors", async () => {
    const view = render(<Connectors />);
    await waitFor(() => expect(api.loadConnections).toHaveBeenCalled());
    expect(view.container.firstChild).toBeTruthy();
    expectNoPane();
  });

  it("Workflow", async () => {
    const view = render(<Workflow workspaceId="w1" agents={[]} />);
    await waitFor(() => expect(api.loadWorkflow).toHaveBeenCalled());
    expect(view.container.firstChild).toBeTruthy();
    expectNoPane();
  });

  it("Cost control", async () => {
    const view = render(<Cost workspaceId="w1" agents={[]} onOpen={() => {}} />);
    await waitFor(() => expect(api.loadCostReport).toHaveBeenCalled());
    expect(view.container.firstChild).toBeTruthy();
    expectNoPane();
  });
});
