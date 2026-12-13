/**
 * Open proposals are not counted in the Inbox: the rail's count and the Dock
 * badge are the task items only, a `task_proposals` change leaves them alone,
 * and a proposal arriving plays no sound. A proposal is a suggestion, not
 * something that waits for the person.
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

const played = (bridge: Bridge) =>
  bridge.invoke.mock.calls.filter(([command]) => command === "play_sound").map(([, args]) => args);
const issuesChange = () => announce({ tables: ["issues"], issueIds: [], runIds: [], reloadAll: false });

describe("the Inbox count with proposals", () => {
  it("counts only the task items, in the folded rail and on the Dock", async () => {
    const bridge = withShell();
    localStorage.setItem("hulahoop.rail", "collapsed");
    api.loadWorkspaceIssues.mockResolvedValue(waiting(2));
    proposals.loadProposals.mockResolvedValue(proposed(3));
    await boot();
    await waitFor(() => expect(proposals.loadProposals).toHaveBeenCalledWith("w1"));
    await waitFor(() => expect(pip("Inbox")).toBe("2"));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 2 }));
    expect(badgeCalls(bridge)).not.toContainEqual({ count: 5 });
  });

  it("counts only the task items in the Inbox row's name, expanded", async () => {
    localStorage.setItem("hulahoop.rail", "expanded");
    api.loadWorkspaceIssues.mockResolvedValue(waiting(2));
    proposals.loadProposals.mockResolvedValue(proposed(3));
    await boot();
    expect(await screen.findByRole("button", { name: "Inbox, 2" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Inbox, 5" })).toBeNull();
  });

  it("shows no count and a Dock badge of zero when only proposals are open", async () => {
    const bridge = withShell();
    localStorage.setItem("hulahoop.rail", "collapsed");
    proposals.loadProposals.mockResolvedValue(proposed(3));
    await boot();
    await waitFor(() => expect(proposals.loadProposals).toHaveBeenCalledWith("w1"));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
    expect(pip("Inbox")).toBeNull();
    expect(badgeCalls(bridge)).not.toContainEqual({ count: 3 });
  });

  it("shows no count in the expanded rail when only proposals are open", async () => {
    localStorage.setItem("hulahoop.rail", "expanded");
    proposals.loadProposals.mockResolvedValue(proposed(4));
    await boot();
    await waitFor(() => expect(proposals.loadProposals).toHaveBeenCalledWith("w1"));
    expect(await screen.findByRole("button", { name: "Inbox" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Inbox, 4" })).toBeNull();
  });

  it("leaves the count alone when a task_proposals change raises the proposals", async () => {
    const bridge = withShell();
    localStorage.setItem("hulahoop.rail", "collapsed");
    api.loadWorkspaceIssues.mockResolvedValue(waiting(1));
    proposals.loadProposals.mockResolvedValue(proposed(2));
    await boot();
    await waitFor(() => expect(pip("Inbox")).toBe("1"));
    const shell = screen.getByTestId("screen-tasks");

    const loads = proposals.loadProposals.mock.calls.length;
    proposals.loadProposals.mockResolvedValue(proposed(5));
    act(() => proposalChange());
    await waitFor(() => expect(proposals.loadProposals.mock.calls.length).toBeGreaterThan(loads));
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 1 }));
    expect(pip("Inbox")).toBe("1");
    expect(badgeCalls(bridge)).not.toContainEqual({ count: 6 });
    expect(screen.getByTestId("screen-tasks")).toBe(shell);
  });

  it("plays no sound when a proposal arrives, while a new task item does", async () => {
    const bridge = withShell();
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    api.loadWorkspaceIssues.mockResolvedValue(waiting(1));
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 1 }));

    const loads = proposals.loadProposals.mock.calls.length;
    proposals.loadProposals.mockResolvedValue(proposed(3));
    act(() => proposalChange());
    await waitFor(() => expect(proposals.loadProposals.mock.calls.length).toBeGreaterThan(loads));
    await act(() => new Promise((resolve) => setTimeout(resolve, 30)));
    expect(played(bridge)).toEqual([]);

    // The same observation hears a task item arrive, so the silence above is the proposal's.
    api.loadWorkspaceIssues.mockResolvedValue(waiting(2));
    act(() => issuesChange());
    await waitFor(() => expect(played(bridge)).toEqual([{ sound: "inbox" }]));
    vi.restoreAllMocks();
  });

  it("leaves the Dock badge at zero when a proposal arrives while the app is not in front", async () => {
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 0 }));
    showDocument = hideDocument();

    const loads = proposals.loadProposals.mock.calls.length;
    proposals.loadProposals.mockResolvedValue(proposed(2));
    act(() => proposalChange());
    await waitFor(() => expect(proposals.loadProposals.mock.calls.length).toBeGreaterThan(loads));
    await act(() => new Promise((resolve) => setTimeout(resolve, 30)));
    expect(lastBadge(bridge)).toEqual({ count: 0 });
    expect(badgeCalls(bridge)).not.toContainEqual({ count: 2 });
  });

  it("keeps the task items counted when proposals cannot be loaded", async () => {
    const bridge = withShell();
    api.loadWorkspaceIssues.mockResolvedValue(waiting(2));
    proposals.loadProposals.mockRejectedValue(new Error("you are not a member of this workspace"));
    await boot();
    await waitFor(() => expect(lastBadge(bridge)).toEqual({ count: 2 }));
  });
});
