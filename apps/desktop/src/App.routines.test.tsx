/**
 * Routines in the shell: the sidebar row sits directly after Skills and counts
 * the active routines, and a report opened from the screen opens Lumi's panel
 * on that message. Screens are stand-ins; the routine list comes from a
 * stubbed `loadRoutines`.
 */
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
const routineApi = vi.hoisted(() => ({ loadRoutines: vi.fn() }));
vi.mock("./routineApi", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./routineApi")>()),
  ...routineApi,
}));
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
// A stand-in that shows how many routines it was given and which it starts on, and opens one report.
vi.mock("./screens/Routines", () => ({
  default: function RoutinesStub({
    routines,
    onOpenReport,
    initialSelectedId,
  }: {
    routines: unknown[];
    onOpenReport: (id: string) => void;
    initialSelectedId?: string | null;
  }) {
    return (
      <div data-testid="screen-routines" data-count={routines.length} data-selected={initialSelectedId ?? ""}>
        <button onClick={() => onOpenReport("m1")}>Open report m1</button>
      </div>
    );
  },
}));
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

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null, timeZone: null };

const routine = (id: string, active: boolean) => ({
  id,
  name: `Routine ${id}`,
  prompt: "Do the thing.",
  schedule: "Daily at 18:00",
  timeZone: "UTC",
  active,
  nextRunAt: active ? "2999-01-01T18:00:00Z" : null,
  runs: [],
});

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
  routineApi.loadRoutines.mockResolvedValue([]);
}

async function boot() {
  localStorage.setItem("hulahoop.rail", "expanded");
  render(<App />);
  await screen.findByTestId("screen-tasks");
}

const labels = () =>
  [...document.querySelectorAll<HTMLElement>(".rail nav button")].map(
    (node) => node.querySelector(".label")?.textContent ?? node.title,
  );

function row(label: string): HTMLElement {
  const button = [...document.querySelectorAll<HTMLElement>(".rail nav button")].find(
    (node) => node.title === label || node.querySelector(".label")?.textContent === label,
  );
  if (!button) throw new Error(`no sidebar row ${label}`);
  return button;
}

beforeEach(() => {
  localStorage.clear();
  primeApi();
});

describe("the Routines row in the sidebar", () => {
  it("comes directly after Skills", async () => {
    await boot();
    const order = labels();
    expect(order).toContain("Routines");
    expect(order.indexOf("Routines")).toBe(order.indexOf("Skills") + 1);
  });

  it("loads the workspace's routines and counts the active ones", async () => {
    routineApi.loadRoutines.mockResolvedValue([routine("a", true), routine("b", false), routine("c", true)]);
    await boot();
    expect(await screen.findByRole("button", { name: "Routines, 2" })).toBeTruthy();
    expect(routineApi.loadRoutines).toHaveBeenCalledWith("w1");
    expect(row("Routines").querySelector(".tally")?.textContent).toBe("2");
  });

  it("shows no count when none is active", async () => {
    routineApi.loadRoutines.mockResolvedValue([routine("b", false)]);
    await boot();
    await waitFor(() => expect(routineApi.loadRoutines).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.getByRole("button", { name: "Routines" })).toBeTruthy();
    expect(row("Routines").querySelector(".tally")).toBeNull();
  });

  it("opens the Routines screen with the list App loaded", async () => {
    routineApi.loadRoutines.mockResolvedValue([routine("a", true), routine("b", false)]);
    await boot();
    await screen.findByRole("button", { name: "Routines, 1" });
    await userEvent.click(row("Routines"));
    expect((await screen.findByTestId("screen-routines")).dataset.count).toBe("2");
  });
});

describe("opening a report from the Routines screen", () => {
  it("opens Lumi's panel on that message", async () => {
    await boot();
    expect(screen.getByTestId("lumi").dataset.open).toBe("no");
    await userEvent.click(row("Routines"));
    await userEvent.click(await screen.findByRole("button", { name: "Open report m1" }));
    const lumi = screen.getByTestId("lumi");
    expect(lumi.dataset.open).toBe("yes");
    expect(lumi.dataset.focus).toBe("m1");
  });
});

describe("opening a routine from Lumi's panel", () => {
  it("shows the Routines screen on that routine and leaves the panel as it was", async () => {
    routineApi.loadRoutines.mockResolvedValue([routine("r1", true), routine("r2", true)]);
    await boot();
    await userEvent.click(screen.getByRole("button", { name: "Open routine r2" }));
    const routines = await screen.findByTestId("screen-routines");
    expect(routines.dataset.selected).toBe("r2");
    expect(screen.queryByTestId("screen-tasks")).toBeNull();
  });

  it("starts the screen on no routine in particular from the sidebar", async () => {
    await boot();
    await userEvent.click(row("Routines"));
    expect((await screen.findByTestId("screen-routines")).dataset.selected).toBe("");
  });
});
