/**
 * The Tasks screen as App feeds it: one task list per refresh, Parents drawn
 * from it, and a board that is never blank while that list loads, reloads or
 * fails. Every screen but Tasks is a stand-in.
 */
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  connect: vi.fn(),
  loadWorkspace: vi.fn(),
  loadWorkspaceIssues: vi.fn(),
  loadBoard: vi.fn(),
  loadDoneIssueCount: vi.fn(),
  loadMilestones: vi.fn(),
  loadArtifacts: vi.fn(),
  loadWorkflow: vi.fn(),
  loadSkills: vi.fn(),
  loadRecentRuns: vi.fn(),
  loadOpenPullRequestCount: vi.fn(),
  loadRunnerCapacity: vi.fn(),
  savedRemote: vi.fn(),
  signOut: vi.fn(),
  gql: vi.fn(),
}));
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));
vi.mock("./changes", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./changes")>()),
  watchWorkspace: () => () => {},
}));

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

// Contract: the task's "Done when" 1, 2 and 5. In Parents the app makes one
// tasks request per refresh (`loadWorkspaceIssues`, never `loadBoard`); refreshes
// arriving while a request is pending leave the cards on screen; the first load
// shows that it is loading, and a failed one says so with a retry.

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };

const task = (number: number, over: Record<string, unknown> = {}) => ({
  id: `t${number}`,
  key: `HUL-${number}`,
  number,
  title: `Task ${number}`,
  status: "todo",
  priority: "medium",
  projectId: null,
  milestoneId: null,
  dueDate: null,
  labels: [],
  assignee: null,
  currentRun: null,
  blockedBy: null,
  pinnedCommentId: null,
  pinnedComment: null,
  moves: [],
  parent: null,
  subTasks: [],
  updatedAt: "2026-12-01T00:00:00Z",
  ...over,
});

const subOf = (number: number) => ({ id: `t${number}`, key: `HUL-${number}`, title: `Task ${number}`, status: "todo", assignee: null, currentRun: null });
/** HUL-1 is a parent of HUL-2 and HUL-3; HUL-4 stands alone. */
const list = () => [
  task(1, { status: "in_progress", subTasks: [subOf(2), subOf(3)] }),
  task(2, { parent: { id: "t1", key: "HUL-1" } }),
  task(3, { parent: { id: "t1", key: "HUL-1" } }),
  task(4),
];

function primeApi() {
  api.connect.mockResolvedValue({ url: "http://localhost", token: "t" });
  api.loadWorkspace.mockResolvedValue({ workspaces: [workspace], workspace, projects: [], agents: [] });
  api.loadWorkspaceIssues.mockResolvedValue(list());
  // The board must not ask for itself; were it to, the answer never lands.
  api.loadBoard.mockReturnValue(new Promise(() => {}));
  api.loadDoneIssueCount.mockResolvedValue(0);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(null);
  api.loadSkills.mockResolvedValue([]);
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadOpenPullRequestCount.mockResolvedValue(0);
  api.loadRunnerCapacity.mockResolvedValue(null);
  api.savedRemote.mockReturnValue(null);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

const drawnIds = () => [...document.querySelectorAll<HTMLElement>("[data-issue-id]")].map((el) => el.dataset.issueId).sort();
const flush = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));
const issuesChanged = () =>
  act(() => announce({ tables: ["issues"], issueIds: [], runIds: [], reloadAll: false }));
/** Refreshes App started: each one loads the done count once, beside the list. */
const refreshes = () => api.loadDoneIssueCount.mock.calls.length;

function pending<T>() {
  let resolve: (value: T) => void = () => {};
  let reject: (cause: unknown) => void = () => {};
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

beforeEach(() => {
  localStorage.clear();
  localStorage.setItem("hulahoop.tasks.layout", "board");
  primeApi();
});

describe("the first load", () => {
  it("shows that it is loading, then the cards", async () => {
    const first = pending<ReturnType<typeof list>>();
    api.loadWorkspaceIssues.mockReturnValueOnce(first.promise);
    render(<App />);
    await screen.findByText("Loading tasks…");
    expect(drawnIds()).toEqual([]);
    await act(async () => first.resolve(list()));
    await waitFor(() => expect(drawnIds()).toEqual(["t1", "t4"]));
    expect(screen.queryByText("Loading tasks…")).toBeNull();
  });

  it("says a failure and loads again on Try again", async () => {
    api.loadWorkspaceIssues.mockRejectedValueOnce(new Error("connection refused"));
    render(<App />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Could not load tasks");
    expect(alert.textContent).toContain("connection refused");
    expect(drawnIds()).toEqual([]);

    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(drawnIds()).toEqual(["t1", "t4"]));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("refreshes in Parents", () => {
  it("make one tasks request each, and none of the board's own", async () => {
    render(<App />);
    await waitFor(() => expect(drawnIds()).toEqual(["t1", "t4"]));
    await flush();
    expect(refreshes()).toBeGreaterThan(0);
    expect(api.loadWorkspaceIssues).toHaveBeenCalledTimes(refreshes());

    for (let change = 0; change < 3; change += 1) {
      const before = refreshes();
      issuesChanged();
      await waitFor(() => expect(refreshes()).toBe(before + 1));
      await flush();
      expect(api.loadWorkspaceIssues).toHaveBeenCalledTimes(refreshes());
    }
    expect(api.loadBoard).not.toHaveBeenCalled();
    expect(drawnIds()).toEqual(["t1", "t4"]);
  });

  it("keep the cards on screen while a request is pending, and draw the new list when it lands", async () => {
    render(<App />);
    await waitFor(() => expect(drawnIds()).toEqual(["t1", "t4"]));
    await flush();

    const slow = pending<ReturnType<typeof list>>();
    api.loadWorkspaceIssues.mockReturnValue(slow.promise);
    for (let change = 0; change < 3; change += 1) {
      issuesChanged();
      await flush();
      expect(drawnIds(), `after change ${change + 1}`).toEqual(["t1", "t4"]);
    }

    await act(async () => slow.resolve([...list(), task(5)]));
    await waitFor(() => expect(drawnIds()).toEqual(["t1", "t4", "t5"]));
    expect(api.loadBoard).not.toHaveBeenCalled();
  });
});
