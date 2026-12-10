/**
 * The menu bar status as App runs it: App hands the shell a summary of what
 * runs and waits, sends it again only when it changed, and a click on a status
 * row arrives as a `hulahoop:menu` event that App turns into a view, a task, an
 * agent's transcript, the New task dialog or Lumi. Screens are stand-ins.
 */
import { act, render, screen, waitFor } from "@testing-library/react";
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
const focusRequests = vi.hoisted(() => [] as string[]);
const focusTabs = vi.hoisted(() => [] as (string | undefined)[]);
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));
vi.mock("./changes", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./changes")>()),
  watchWorkspace: () => () => {},
}));

vi.mock("./screens/Tasks", async () => ({
  default: function TasksStub({ openId, onOpenAgent }: { openId?: string | null; onOpenAgent?: (agentId: string) => void }) {
    return (
      <div data-testid="screen-tasks" data-open={openId ?? ""}>
        <button type="button" onClick={() => onOpenAgent?.("a2")}>
          stub open live view
        </button>
      </div>
    );
  },
}));
vi.mock("./screens/Agents", async () => {
  const { useEffect } = await import("react");
  return {
    default: function AgentsStub({
      focusAgentId,
      focusTab,
      onFocusHandled,
    }: {
      focusAgentId?: string | null;
      focusTab?: string;
      onFocusHandled?: () => void;
    }) {
      useEffect(() => {
        if (focusAgentId) {
          focusRequests.push(focusAgentId);
          focusTabs.push(focusTab);
          onFocusHandled?.();
        }
      }, [focusAgentId, focusTab, onFocusHandled]);
      return <div data-testid="screen-agents" />;
    },
  };
});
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
vi.mock("./screens/Connect", async () => ({ default: (await import("./test/screenStubs")).stub("connect") }));
vi.mock("./screens/Settings", async () => ({ default: (await import("./test/screenStubs")).stub("settings") }));
vi.mock("./screens/Palette", async () => ({ default: (await import("./test/screenStubs")).stub("palette") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).stub("workspace-menu") }));

import App from "./App";
import { announce } from "./changes";
import { forgetSentStatus, type StatusSummary } from "./statusMenu";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };
const developer = { id: "a1", name: "Developer", adapter: "pi", model: "m", connector: null, agentsMd: "", skills: [] };

const task = (number: number, status: string) => ({
  id: `t${number}`,
  key: `HUL-${number}`,
  number,
  title: `Task ${number}`,
  status,
  priority: "medium",
  projectId: null,
  milestoneId: null,
  dueDate: null,
  assignee: null,
  currentRun: null,
  blockedBy: null,
  pinnedCommentId: null,
  pinnedComment: null,
  moves: [],
  updatedAt: "2026-12-01T00:00:00Z",
});

const runningRun = {
  id: "r1",
  issueId: "t1",
  agentId: "a1",
  status: "running",
  adapter: "pi",
  model: "m",
  attempt: 1,
  tokensIn: 0,
  tokensOut: 0,
  error: null,
  startedAt: "2026-12-01T09:00:00Z",
  finishedAt: null,
  headBookmark: null,
};

const costReport = {
  period: "mtd",
  month: { equivalentUsd: 12.5, tokensIn: 0, tokensOut: 0 },
  planUsage: [],
  monthElapsedDays: 15,
  monthTotalDays: 30,
  settings: { apiBudgetUsd: 100, successTargetPercent: null },
  plans: [],
};

function primeApi() {
  api.connect.mockResolvedValue({ url: "http://localhost", token: "t" });
  api.loadWorkspace.mockResolvedValue({ workspaces: [workspace], workspace, projects: [], agents: [developer] });
  api.loadWorkspaceIssues.mockResolvedValue([task(1, "in_progress")]);
  api.loadDoneIssueCount.mockResolvedValue(0);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(null);
  api.loadSkills.mockResolvedValue([]);
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadOpenPullRequestCount.mockResolvedValue(0);
  api.loadCostReport.mockResolvedValue(costReport);
  api.savedRemote.mockReturnValue(null);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

/** Installs a stand-in desktop shell whose every command succeeds. */
function withShell(): Bridge {
  const bridge: Bridge = { invoke: vi.fn().mockResolvedValue(null) };
  shellWindow.__TAURI_INTERNALS__ = bridge;
  return bridge;
}

function menu(id: string) {
  act(() => {
    window.dispatchEvent(new CustomEvent("hulahoop:menu", { detail: id }));
  });
}

async function boot() {
  render(<App />);
  await screen.findByTestId("screen-tasks");
}

const lumiOpen = () => screen.getByTestId("lumi").dataset.open === "yes";
const statusCalls = (bridge: Bridge) =>
  bridge.invoke.mock.calls.filter(([command]) => command === "set_status").map(([, args]) => (args as { summary: StatusSummary }).summary);
const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));

beforeEach(() => {
  localStorage.clear();
  focusRequests.length = 0;
  focusTabs.length = 0;
  delete shellWindow.__TAURI_INTERNALS__;
  forgetSentStatus();
  primeApi();
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
  document.querySelectorAll("dialog[data-test-blocker]").forEach((node) => node.remove());
});

describe("status menu clicks", () => {
  it("open Agents, the Inbox, Cost control and Milestones", async () => {
    withShell();
    await boot();
    for (const [id, name] of [
      ["status.go.agents", "agents"],
      ["status.go.inbox", "inbox"],
      ["status.go.cost", "cost"],
      ["status.go.milestones", "milestones"],
    ]) {
      menu(id);
      expect(screen.getByTestId(`screen-${name}`), id).toBeTruthy();
    }
  });

  it("open a task", async () => {
    withShell();
    await boot();
    menu("status.go.inbox");
    menu("status.task:t1");
    expect(screen.getByTestId("screen-tasks").dataset.open).toBe("t1");
  });

  it("open an agent's transcript on Agents, asking once", async () => {
    withShell();
    await boot();
    menu("status.agent:a1");
    expect(screen.getByTestId("screen-agents")).toBeTruthy();
    await waitFor(() => expect(focusRequests).toEqual(["a1"]));
    expect(focusTabs).toEqual(["tx"]);
    menu("status.go.inbox");
    menu("status.go.agents");
    await flush();
    expect(focusRequests).toEqual(["a1"]);
  });

  it("close the palette when they go somewhere", async () => {
    withShell();
    await boot();
    menu("view.search");
    expect(screen.getByTestId("screen-palette")).toBeTruthy();
    menu("status.go.cost");
    expect(screen.queryByTestId("screen-palette")).toBeNull();
    expect(screen.getByTestId("screen-cost")).toBeTruthy();
  });

  it("open the New task dialog", async () => {
    withShell();
    await boot();
    menu("status.new_task");
    expect(screen.getByTestId("screen-new-task")).toBeTruthy();
  });

  it("open Lumi, and leave it open when asked twice", async () => {
    withShell();
    await boot();
    menu("status.lumi");
    expect(lumiOpen()).toBe(true);
    menu("status.lumi");
    expect(lumiOpen()).toBe(true);
  });

  it("change nothing while Settings is open", async () => {
    withShell();
    await boot();
    menu("settings");
    for (const id of ["status.go.inbox", "status.task:t1", "status.agent:a1", "status.new_task", "status.lumi"]) menu(id);
    expect(screen.getByTestId("screen-tasks").dataset.open).toBe("");
    expect(screen.queryByTestId("screen-new-task")).toBeNull();
    expect(lumiOpen()).toBe(false);
  });

  it("open Lumi but wait with New task and navigation while a dialog is open", async () => {
    withShell();
    await boot();
    const blocker = document.createElement("dialog");
    blocker.setAttribute("open", "");
    blocker.dataset.testBlocker = "";
    document.body.appendChild(blocker);
    menu("status.new_task");
    menu("status.go.inbox");
    menu("status.task:t1");
    expect(screen.queryByTestId("screen-new-task")).toBeNull();
    expect(screen.getByTestId("screen-tasks").dataset.open).toBe("");
    menu("status.lumi");
    expect(lumiOpen()).toBe(true);
  });
});

describe("the summary sent to the shell", () => {
  it("is sent after the first load, with the month's spend", async () => {
    const bridge = withShell();
    api.loadRecentRuns.mockResolvedValue([runningRun]);
    await boot();
    await waitFor(() => expect(statusCalls(bridge).at(-1)?.sections.some((s) => s.heading === "Spend")).toBe(true));
    const last = statusCalls(bridge).at(-1)!;
    expect(last.state).toBe("running");
    expect(last.label).toBe("Hulahoop: 1 running");
    expect(api.loadCostReport).toHaveBeenCalledWith("w1", "mtd", null, null);
  });

  it("is not sent again after a refresh that changed nothing", async () => {
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(statusCalls(bridge).at(-1)?.sections.some((s) => s.heading === "Spend")).toBe(true));
    await flush();
    const before = statusCalls(bridge).length;
    const loads = api.loadWorkspaceIssues.mock.calls.length;
    act(() => announce({ tables: ["issues", "runs"], issueIds: [], runIds: [], reloadAll: false }));
    await waitFor(() => expect(api.loadWorkspaceIssues.mock.calls.length).toBeGreaterThan(loads));
    await flush();
    expect(statusCalls(bridge)).toHaveLength(before);
  });

  it("is sent again within one refresh after a task moves to review", async () => {
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(statusCalls(bridge).at(-1)?.sections.some((s) => s.heading === "Spend")).toBe(true));
    await flush();
    api.loadWorkspaceIssues.mockResolvedValue([task(1, "in_review")]);
    act(() => announce({ tables: ["issues"], issueIds: ["t1"], runIds: [], reloadAll: false }));
    await waitFor(() => expect(statusCalls(bridge).at(-1)?.state).toBe("waiting"));
    expect(statusCalls(bridge).at(-1)?.label).toBe("Hulahoop: 1 waiting on you");
  });

  it("says not connected until the workspace is on screen", async () => {
    const bridge = withShell();
    api.loadWorkspace.mockReturnValue(new Promise(() => {}));
    render(<App />);
    await screen.findByTestId("screen-connect");
    await waitFor(() =>
      expect(statusCalls(bridge).at(-1)).toEqual({ state: "idle", label: "Hulahoop: not connected", sections: [] }),
    );
  });

  it("costs a browser tab no cost query", async () => {
    await boot();
    await flush();
    expect(api.loadCostReport).not.toHaveBeenCalled();
  });
});

// The task panel's agent box: "Open live view" goes to that agent on the
// Agents screen with its Diff tab showing.
describe("Open live view from the task panel", () => {
  it("opens Agents with that agent on the Diff tab, asking once", async () => {
    withShell();
    await boot();
    menu("status.go.inbox");
    menu("status.task:t1");
    await act(async () => {
      screen.getByRole("button", { name: "stub open live view" }).click();
    });
    expect(screen.getByTestId("screen-agents")).toBeTruthy();
    await waitFor(() => expect(focusRequests).toEqual(["a2"]));
    expect(focusTabs).toEqual(["diff"]);
  });
});

// The sounds as App runs them: the first list is the baseline, and a later
// list with one more task waiting on the person plays the Inbox sound.
describe("the sounds handed to the shell (Done when 1)", () => {
  const soundCalls = (bridge: Bridge) =>
    bridge.invoke.mock.calls.filter(([command]) => command === "play_sound").map(([, args]) => args);

  it("plays nothing on load, then the Inbox sound when a task becomes blocked", async () => {
    const bridge = withShell();
    api.loadWorkspaceIssues.mockResolvedValue([task(1, "in_progress"), task(2, "blocked")]);
    await boot();
    await flush();
    expect(soundCalls(bridge)).toEqual([]);
    api.loadWorkspaceIssues.mockResolvedValue([task(1, "blocked"), task(2, "blocked")]);
    act(() => announce({ tables: ["issues"], issueIds: ["t1"], runIds: [], reloadAll: false }));
    await waitFor(() => expect(soundCalls(bridge)).toEqual([{ sound: "inbox" }]));
    await flush();
    expect(soundCalls(bridge)).toEqual([{ sound: "inbox" }]);
  });
});
