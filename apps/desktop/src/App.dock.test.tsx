/**
 * The Inbox count on the app's icon, as App runs it: App hands the shell the
 * number of Inbox items through `set_dock_badge`, zero when nothing waits or
 * no workspace is on screen, and follows a pushed change while the window is
 * hidden. The shell's own drawing is tested in src-tauri/src/dock/tests.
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
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));
vi.mock("./changes", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./changes")>()),
  watchWorkspace: () => () => {},
}));

vi.mock("./screens/Tasks", async () => ({ default: (await import("./test/screenStubs")).stub("tasks") }));
vi.mock("./screens/Milestones", async () => ({ default: (await import("./test/screenStubs")).creating("milestones") }));
vi.mock("./screens/Misc", async () => {
  const { stub, creating } = await import("./test/screenStubs");
  return { Projects: creating("projects"), Activity: stub("activity") };
});
vi.mock("./screens/Inbox", async () => ({ default: (await import("./test/screenStubs")).stub("inbox") }));
vi.mock("./screens/Artifacts", async () => ({ default: (await import("./test/screenStubs")).stub("artifacts") }));
vi.mock("./screens/Agents", async () => ({ default: (await import("./test/screenStubs")).stub("agents") }));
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
import { forgetSentBadge } from "./dockBadge";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };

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
  updatedAt: new Date().toISOString(),
});

/** `n` tasks in review: each is one Inbox item. */
const waiting = (n: number) => Array.from({ length: n }, (_, i) => task(i + 1, "in_review"));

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
  api.loadCostReport.mockResolvedValue(null);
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

async function boot() {
  render(<App />);
  await screen.findByTestId("screen-tasks");
}

const badgeCalls = (bridge: Bridge) =>
  bridge.invoke.mock.calls.filter(([command]) => command === "set_dock_badge").map(([, args]) => args);
const lastBadge = (bridge: Bridge) => badgeCalls(bridge).at(-1);

/** Makes the page look hidden, as when the window is closed to the Dock; returns the undo. */
function hideDocument(): () => void {
  Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
  Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
  document.dispatchEvent(new Event("visibilitychange"));
  return () => {
    delete (document as unknown as Record<string, unknown>).visibilityState;
    delete (document as unknown as Record<string, unknown>).hidden;
  };
}

let showDocument: (() => void) | null = null;

beforeEach(() => {
  localStorage.clear();
  delete shellWindow.__TAURI_INTERNALS__;
  forgetSentBadge();
  primeApi();
});
afterEach(() => {
  showDocument?.();
  showDocument = null;
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("the app's icon", () => {
  it("carries the Inbox count", async () => {
    const bridge = withShell();
    api.loadWorkspaceIssues.mockResolvedValue(waiting(3));
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 3 }));
  });

  it("carries nothing when the Inbox is empty", async () => {
    const bridge = withShell();
    api.loadWorkspaceIssues.mockResolvedValue([task(1, "todo")]);
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
  });

  it("carries nothing until a workspace is on screen", async () => {
    const bridge = withShell();
    api.loadWorkspaceIssues.mockResolvedValue(waiting(3));
    api.loadWorkspace.mockReturnValue(new Promise(() => {}));
    render(<App />);
    await screen.findByTestId("screen-connect");
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
    expect(badgeCalls(bridge)).not.toContainEqual({ count: 3 });
  });

  it("follows a change that arrives while the app is not in front", async () => {
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
    showDocument = hideDocument();
    expect(document.visibilityState).toBe("hidden");

    api.loadWorkspaceIssues.mockResolvedValue(waiting(4));
    act(() => announce({ tables: ["issues"], issueIds: ["t1"], runIds: [], reloadAll: false }));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 4 }));

    api.loadWorkspaceIssues.mockResolvedValue([]);
    act(() => announce({ tables: ["issues"], issueIds: ["t1"], runIds: [], reloadAll: false }));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
  });
});
