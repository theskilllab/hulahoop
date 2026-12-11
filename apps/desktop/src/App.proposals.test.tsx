/**
 * Done 5 of HUL-38: open proposals count in the Inbox. The rail's count and
 * badge and the Dock badge are task items plus open proposals, and they follow
 * a `task_proposals` change with no reload of the app.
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
const proposals = vi.hoisted(() => ({ loadProposals: vi.fn() }));
vi.mock("./proposals", async (importOriginal) => ({ ...(await importOriginal<typeof import("./proposals")>()), ...proposals }));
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
  proposals.loadProposals.mockResolvedValue([]);
});
afterEach(() => {
  showDocument?.();
  showDocument = null;
  delete shellWindow.__TAURI_INTERNALS__;
});

/** An open proposal, as `loadProposals` returns it. */
const proposal = (n: number) => ({
  id: `p${n}`,
  title: `Proposal ${n}`,
  body: "What to do.",
  reason: "Seen while reviewing.",
  state: "open",
  createdAt: new Date(Date.now() - n * 60_000).toISOString(),
  projectId: null,
  proposedBy: "Reviewer",
  fromTask: { id: "t1", key: "HUL-1", title: "Task 1" },
  task: null,
});
const proposed = (n: number) => Array.from({ length: n }, (_, i) => proposal(i + 1));

/** The sidebar button whose title or name starts with `label`. */
function row(label: string): HTMLElement {
  const button = [...document.querySelectorAll<HTMLElement>(".rail nav button")].find(
    (node) => node.title === label || node.querySelector(".label")?.textContent === label,
  );
  if (!button) throw new Error(`no sidebar row ${label}`);
  return button;
}
const pip = (label: string) => row(label).querySelector(".pip")?.textContent ?? null;

const proposalChange = () => announce({ tables: ["task_proposals"], issueIds: [], runIds: [], reloadAll: false });

describe("the Inbox count with proposals", () => {
  it("adds open proposals to the task items, in the rail and on the Dock", async () => {
    const bridge = withShell();
    localStorage.setItem("hulahoop.rail", "collapsed");
    api.loadWorkspaceIssues.mockResolvedValue(waiting(2));
    proposals.loadProposals.mockResolvedValue(proposed(3));
    await boot();
    await waitFor(() => expect(pip("Inbox")).toBe("5"));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 5 }));
    expect(proposals.loadProposals).toHaveBeenCalledWith("w1");
  });

  it("says the count in the Inbox row's name, expanded", async () => {
    localStorage.setItem("hulahoop.rail", "expanded");
    proposals.loadProposals.mockResolvedValue(proposed(4));
    await boot();
    expect(await screen.findByRole("button", { name: "Inbox, 4" })).toBeTruthy();
  });

  it("follows a task_proposals change without a reload", async () => {
    const bridge = withShell();
    localStorage.setItem("hulahoop.rail", "collapsed");
    api.loadWorkspaceIssues.mockResolvedValue(waiting(1));
    proposals.loadProposals.mockResolvedValue(proposed(2));
    await boot();
    await waitFor(() => expect(pip("Inbox")).toBe("3"));
    const shell = screen.getByTestId("screen-tasks");

    proposals.loadProposals.mockResolvedValue(proposed(5));
    act(() => proposalChange());
    await waitFor(() => expect(pip("Inbox")).toBe("6"));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 6 }));

    proposals.loadProposals.mockResolvedValue([]);
    act(() => proposalChange());
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 1 }));
    expect(pip("Inbox")).toBe("1");
    expect(screen.getByTestId("screen-tasks")).toBe(shell);
  });

  it("follows a proposal change while the app is not in front", async () => {
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
    showDocument = hideDocument();

    proposals.loadProposals.mockResolvedValue(proposed(2));
    act(() => proposalChange());
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 2 }));
  });

  it("keeps the task items counted when proposals cannot be loaded", async () => {
    const bridge = withShell();
    api.loadWorkspaceIssues.mockResolvedValue(waiting(2));
    proposals.loadProposals.mockRejectedValue(new Error("you are not a member of this workspace"));
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 2 }));
  });
});
