/**
 * The compatibility check as App runs it: beside the first load on start-up and
 * after connecting to another server, raising the banner before any screen has
 * asked the server for anything, and never holding the app for long.
 * Screens are stand-ins, so no screen request is made at all.
 */
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  connect: vi.fn(),
  loadWorkspace: vi.fn(),
  loadWorkspaceIssues: vi.fn(),
  loadDoneIssueCount: vi.fn(),
  loadMilestones: vi.fn(),
  loadArtifacts: vi.fn(),
  loadWorkflow: vi.fn(),
  loadSkills: vi.fn(),
  loadRecentRuns: vi.fn(),
  loadOpenPullRequestCount: vi.fn(),
  loadCostReport: vi.fn(),
  savedRemote: vi.fn(),
  signOut: vi.fn(),
  gql: vi.fn(),
}));
const check = vi.hoisted(() => ({ checkServer: vi.fn(), whenServerLacks: vi.fn(() => () => {}) }));
const proposals = vi.hoisted(() => ({ loadProposals: vi.fn() }));

vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));
vi.mock("./serverCheck", () => check);
vi.mock("./proposals", async (importOriginal) => ({ ...(await importOriginal<typeof import("./proposals")>()), ...proposals }));
const routineApi = vi.hoisted(() => ({ loadRoutines: vi.fn() }));
vi.mock("./routineApi", async (importOriginal) => ({ ...(await importOriginal<typeof import("./routineApi")>()), ...routineApi }));
vi.mock("./changes", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./changes")>()),
  watchWorkspace: () => () => {},
}));

vi.mock("./screens/Tasks", async () => ({ default: (await import("./test/screenStubs")).stub("tasks") }));
vi.mock("./screens/Agents", async () => ({ default: (await import("./test/screenStubs")).stub("agents") }));
vi.mock("./screens/Milestones", async () => ({ default: (await import("./test/screenStubs")).creating("milestones") }));
vi.mock("./screens/Misc", async () => {
  const { stub, creating } = await import("./test/screenStubs");
  return { Projects: creating("projects"), Activity: stub("activity") };
});
vi.mock("./screens/Inbox", async () => ({ default: (await import("./test/screenStubs")).stub("inbox") }));
vi.mock("./screens/Artifacts", async () => ({ default: (await import("./test/screenStubs")).stub("artifacts") }));
vi.mock("./screens/Skills", async () => ({ default: (await import("./test/screenStubs")).stub("skills") }));
vi.mock("./screens/Workflow", async () => ({ default: (await import("./test/screenStubs")).stub("workflow") }));
vi.mock("./screens/Connectors", async () => ({ Connectors: (await import("./test/screenStubs")).stub("connectors") }));
vi.mock("./screens/Cost", async () => ({ default: (await import("./test/screenStubs")).stub("cost") }));
vi.mock("./screens/PullRequests", async () => ({ default: (await import("./test/screenStubs")).stub("prs") }));
vi.mock("./screens/Connect", () => ({
  default: function ConnectStub({ status, onConnected }: { status?: string | null; onConnected: () => void }) {
    return (
      <div data-testid="screen-connect">
        {status && <p className="hint">{status}</p>}
        <button type="button" onClick={onConnected}>
          stub connect
        </button>
      </div>
    );
  },
}));
vi.mock("./screens/Settings", async () => ({ default: (await import("./test/screenStubs")).stub("settings") }));
vi.mock("./screens/Palette", async () => ({ default: (await import("./test/screenStubs")).stub("palette") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).stub("workspace-menu") }));

import App from "./App";
import { clearOutdated, reportOutdated } from "./serverAge";

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };

function primeApi() {
  api.connect.mockResolvedValue({ url: "http://localhost", token: "t" });
  api.loadWorkspace.mockResolvedValue({ workspaces: [workspace], workspace, projects: [], agents: [] });
  api.loadWorkspaceIssues.mockResolvedValue([]);
  api.loadDoneIssueCount.mockResolvedValue(0);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(null);
  api.loadSkills.mockResolvedValue([]);
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadOpenPullRequestCount.mockResolvedValue(0);
  api.loadCostReport.mockResolvedValue({
    period: "mtd",
    month: { equivalentUsd: 0, tokensIn: 0, tokensOut: 0 },
    planUsage: [],
    monthElapsedDays: 1,
    monthTotalDays: 30,
    settings: { apiBudgetUsd: null, successTargetPercent: null },
    plans: [],
  });
  api.savedRemote.mockReturnValue(null);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
  proposals.loadProposals.mockResolvedValue([]);
  routineApi.loadRoutines.mockResolvedValue([]);
}

const CHECKING = "Checking compatibility…";
const OLDER = "This server is older than the app needs.";
const advance = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const banner = () => screen.queryAllByRole("status").find((node) => node.textContent?.includes(OLDER));

beforeEach(() => {
  localStorage.clear();
  primeApi();
  check.checkServer.mockResolvedValue(undefined);
});

afterEach(() => {
  act(() => clearOutdated());
  vi.useRealTimers();
});

describe("the check on connect", () => {
  it("raises the banner, with the affected screens, before any screen asked for anything", async () => {
    check.checkServer.mockImplementation(async () => reportOutdated(["Tasks"]));
    render(<App />);
    await screen.findByTestId("screen-tasks");
    expect(check.checkServer).toHaveBeenCalledTimes(1);
    expect(banner()?.textContent).toContain("Affected: Tasks.");
    expect(api.gql).not.toHaveBeenCalled();
  });

  it("shows nothing when the server offers everything", async () => {
    render(<App />);
    await screen.findByTestId("screen-tasks");
    expect(check.checkServer).toHaveBeenCalledTimes(1);
    expect(banner()).toBeUndefined();
    expect(screen.queryByText(CHECKING)).toBeNull();
  });

  it("starts beside the first load, not after it", async () => {
    api.loadWorkspace.mockReturnValue(new Promise(() => {}));
    render(<App />);
    await screen.findByTestId("screen-connect");
    await act(async () => {});
    expect(check.checkServer).toHaveBeenCalledTimes(1);
  });

  it("runs again after connecting to another server", async () => {
    api.connect.mockRejectedValueOnce(new Error("no server here"));
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "stub connect" }));
    await screen.findByTestId("screen-tasks");
    expect(api.connect).toHaveBeenCalledTimes(2);
    expect(check.checkServer).toHaveBeenCalledTimes(1);
  });

});

describe("a slow check", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    check.checkServer.mockReturnValue(new Promise(() => {}));
  });

  it("says it is checking only once it has taken long enough to notice", async () => {
    render(<App />);
    await advance(0);
    expect(screen.getByTestId("screen-connect")).toBeTruthy();
    await advance(300);
    expect(screen.queryByText(CHECKING)).toBeNull();
    await advance(200);
    expect(screen.getByText(CHECKING)).toBeTruthy();
  });

  it("does not hold the app past five seconds", async () => {
    render(<App />);
    await advance(4_900);
    expect(screen.queryByTestId("screen-tasks")).toBeNull();
    await advance(200);
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
    expect(screen.queryByText(CHECKING)).toBeNull();
  });

  it("still raises the banner when it lands after the app went on", async () => {
    let land: () => void = () => {};
    check.checkServer.mockReturnValue(
      new Promise<void>((resolve) => {
        land = () => {
          reportOutdated(["Agents"]);
          resolve();
        };
      }),
    );
    render(<App />);
    await advance(5_100);
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
    expect(banner()).toBeUndefined();
    await act(async () => land());
    expect(banner()?.textContent).toContain("Affected: Agents.");
  });
});
