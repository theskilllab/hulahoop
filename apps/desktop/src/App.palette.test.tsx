/**
 * The palette with App's list (Done when 4 and 5): when App's list already
 * holds done tasks, opening the palette loads nothing and still finds a done
 * task; when App's list lacks them and the palette's own load fails, the
 * palette says so in one line and still lists App's tasks, at the desktop
 * width and at a phone's. Screens are stand-ins; the palette is the real one.
 */
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
vi.mock("./screens/Routines", async () => ({ default: (await import("./test/screenStubs")).stub("routines") }));
vi.mock("./screens/Workflow", async () => ({ default: (await import("./test/screenStubs")).stub("workflow") }));
vi.mock("./screens/Connectors", async () => ({ Connectors: (await import("./test/screenStubs")).stub("connectors") }));
vi.mock("./screens/Cost", async () => ({ default: (await import("./test/screenStubs")).stub("cost") }));
vi.mock("./screens/PullRequests", async () => ({ default: (await import("./test/screenStubs")).stub("prs") }));
vi.mock("./screens/Connect", async () => ({ default: (await import("./test/screenStubs")).stub("connect") }));
vi.mock("./screens/Settings", async () => ({ default: (await import("./test/screenStubs")).stub("settings") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).stub("workspace-menu") }));

import App from "./App";
import { atPhoneWidth, resetWidth } from "./test/device";

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };

const task = (number: number, status: string, title: string) => ({
  id: `t${number}`,
  key: `HUL-${number}`,
  number,
  title,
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
  parent: null,
  subTasks: [],
  moves: [],
  updatedAt: new Date().toISOString(),
});

const open = task(1, "todo", "Open work on the board");
const finished = task(2, "done", "Finished long ago");
const FAILURE = "Could not load finished tasks. Search covers open tasks only.";

function primeApi() {
  api.connect.mockResolvedValue({ url: "http://localhost", token: "t" });
  api.loadWorkspace.mockResolvedValue({ workspaces: [workspace], workspace, projects: [], agents: [] });
  api.loadWorkspaceIssues.mockImplementation(async (_id: string, includeDone?: boolean) =>
    includeDone ? [open, finished] : [open],
  );
  api.loadDoneIssueCount.mockResolvedValue(1);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(null);
  api.loadSkills.mockResolvedValue([]);
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadOpenPullRequestCount.mockResolvedValue(0);
  api.savedRemote.mockReturnValue(null);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

function menu(id: string) {
  act(() => {
    window.dispatchEvent(new CustomEvent("hulahoop:menu", { detail: id }));
  });
}

function openPalette() {
  act(() => {
    window.dispatchEvent(new Event("hulahoop:search"));
  });
}

const pause = (ms: number) => act(() => new Promise((done) => setTimeout(done, ms)));
const field = () => screen.getByPlaceholderText("Jump to a task, an agent, a view…");
const options = () => screen.queryAllByRole("option").map((option) => option.textContent ?? "");

async function boot() {
  render(<App />);
  await screen.findByTestId("screen-tasks");
  await waitFor(() => expect(api.loadWorkspaceIssues).toHaveBeenCalledWith("w1", false));
}

beforeEach(() => {
  localStorage.clear();
  for (const mock of Object.values(api)) mock.mockReset();
  primeApi();
});
afterEach(() => resetWidth());

describe("the palette with done tasks already in App's list", () => {
  it("makes no task request and finds a done task", async () => {
    await boot();
    menu("go.milestones");
    await screen.findByTestId("screen-milestones");
    await waitFor(() => expect(api.loadWorkspaceIssues).toHaveBeenCalledWith("w1", true));
    await pause(50);
    api.loadWorkspaceIssues.mockClear();
    openPalette();
    await screen.findByRole("dialog");
    fireEvent.change(field(), { target: { value: "HUL-2" } });
    await waitFor(() => expect(options().some((text) => text.includes("Finished long ago"))).toBe(true));
    await pause(50);
    expect(api.loadWorkspaceIssues).not.toHaveBeenCalled();
    expect(screen.queryByText(FAILURE)).toBeNull();
  });
});

describe("the palette when its own load fails", () => {
  const failing = () =>
    api.loadWorkspaceIssues.mockImplementation(async (_id: string, includeDone?: boolean) => {
      if (includeDone) throw new Error("offline");
      return [open];
    });

  async function showsTheLine() {
    await boot();
    failing();
    openPalette();
    await screen.findByRole("dialog");
    const line = await screen.findByText(FAILURE);
    expect(line.getAttribute("role")).toBe("status");
    expect(line.closest(".palette-list")).toBeTruthy();
    expect(line.closest("[role='option']")).toBeNull();
    expect(options().some((text) => text.includes("Open work on the board"))).toBe(true);
    fireEvent.change(field(), { target: { value: "HUL-1" } });
    await waitFor(() => expect(options().some((text) => text.includes("Open work on the board"))).toBe(true));
    expect(screen.getByText(FAILURE)).toBeTruthy();
  }

  it("shows the failure line and still lists App's tasks at the desktop width", async () => {
    await showsTheLine();
  });

  it("shows the failure line and still lists App's tasks at a phone's width", async () => {
    atPhoneWidth();
    await showsTheLine();
  });

  it("shows no line when the load succeeds", async () => {
    await boot();
    openPalette();
    await screen.findByRole("dialog");
    await waitFor(() => expect(api.loadWorkspaceIssues).toHaveBeenCalledWith("w1", true));
    fireEvent.change(field(), { target: { value: "HUL-2" } });
    await waitFor(() => expect(options().some((text) => text.includes("Finished long ago"))).toBe(true));
    expect(screen.queryByText(FAILURE)).toBeNull();
  });
});
