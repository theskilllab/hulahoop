/**
 * The sidebar's counts as App draws them: Inbox and Pull requests are
 * highlighted, keep a corner badge when the sidebar is folded (capped at
 * "99+"), and every counted row says its count in its accessible name.
 * Screens are stand-ins; only the rail is under test.
 */
import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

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
  api.savedRemote.mockReturnValue(null);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

async function boot(rail: "collapsed" | "expanded") {
  localStorage.setItem("hulahoop.rail", rail);
  render(<App />);
  await screen.findByTestId("screen-tasks");
}

/** The sidebar button whose title or name starts with `label`. */
function row(label: string): HTMLElement {
  const button = [...document.querySelectorAll<HTMLElement>(".rail nav button")].find(
    (node) => node.title === label || node.querySelector(".label")?.textContent === label,
  );
  if (!button) throw new Error(`no sidebar row ${label}`);
  return button;
}

const pip = (label: string) => row(label).querySelector(".pip")?.textContent ?? null;
const tally = (label: string) => row(label).querySelector(".tally");

beforeEach(() => {
  localStorage.clear();
  primeApi();
});

describe("the folded sidebar", () => {
  it("badges Inbox and Pull requests with their counts, and no other row", async () => {
    api.loadWorkspaceIssues.mockResolvedValue(waiting(3));
    api.loadOpenPullRequestCount.mockResolvedValue(7);
    await boot("collapsed");
    await waitFor(() => expect(pip("Inbox")).toBe("3"));
    await waitFor(() => expect(pip("Pull requests")).toBe("7"));
    expect(pip("Tasks")).toBeNull();
    expect(document.querySelectorAll(".rail nav .pip")).toHaveLength(2);
  });

  it("hides the badge from screen readers, which hear the count in the name", async () => {
    api.loadWorkspaceIssues.mockResolvedValue(waiting(3));
    await boot("collapsed");
    await waitFor(() => expect(pip("Inbox")).toBe("3"));
    expect(row("Inbox").querySelector(".pip")?.getAttribute("aria-hidden")).toBe("true");
  });

  it("shows no badge at zero", async () => {
    await boot("collapsed");
    await waitFor(() => expect(api.loadOpenPullRequestCount).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(document.querySelectorAll(".rail nav .pip")).toHaveLength(0);
  });

  it("caps a count over 99 at 99+", async () => {
    api.loadOpenPullRequestCount.mockResolvedValue(120);
    await boot("collapsed");
    await waitFor(() => expect(pip("Pull requests")).toBe("99+"));
  });

  it("shows the same number as the expanded sidebar", async () => {
    api.loadOpenPullRequestCount.mockResolvedValue(120);
    await boot("expanded");
    await waitFor(() => expect(tally("Pull requests")?.textContent).toBe("120"));
    expect(document.querySelectorAll(".rail nav .pip")).toHaveLength(0);
  });
});

describe("the expanded sidebar", () => {
  it("highlights the Pull requests count like the Inbox count", async () => {
    api.loadWorkspaceIssues.mockResolvedValue(waiting(3));
    api.loadOpenPullRequestCount.mockResolvedValue(7);
    await boot("expanded");
    await waitFor(() => expect(tally("Pull requests")?.textContent).toBe("7"));
    expect(tally("Pull requests")?.classList.contains("hot")).toBe(true);
    expect(tally("Inbox")?.classList.contains("hot")).toBe(true);
  });

  it("counts every open pull request the server reports", async () => {
    api.loadOpenPullRequestCount.mockResolvedValue(42);
    await boot("expanded");
    await waitFor(() => expect(tally("Pull requests")?.textContent).toBe("42"));
    expect(api.loadOpenPullRequestCount).toHaveBeenCalled();
  });
});

describe("each row's accessible name", () => {
  for (const rail of ["collapsed", "expanded"] as const) {
    it(`says the count, ${rail}`, async () => {
      api.loadWorkspaceIssues.mockResolvedValue(waiting(3));
      api.loadOpenPullRequestCount.mockResolvedValue(7);
      await boot(rail);
      expect(await screen.findByRole("button", { name: "Inbox, 3" })).toBeTruthy();
      expect(await screen.findByRole("button", { name: "Pull requests, 7" })).toBeTruthy();
    });

    it(`is the plain label at zero, ${rail}`, async () => {
      await boot(rail);
      await waitFor(() => expect(api.loadOpenPullRequestCount).toHaveBeenCalled());
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(screen.getByRole("button", { name: "Inbox" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Pull requests" })).toBeTruthy();
    });
  }
});
