/**
 * App at a phone's width and at the Mac's: the phone shows a tab bar with five
 * tabs and no rail, opens its own Settings screen, and falls back to Tasks
 * for a screen it does not have; the Mac width keeps the rail as it is today.
 * Screens are stand-ins, as in App.rail.test.tsx.
 */
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
vi.mock("./screens/Settings", async () => ({ default: (await import("./test/screenStubs")).SettingsProbe }));
vi.mock("./screens/PhoneSettings", async () => ({ default: (await import("./test/screenStubs")).PhoneSettingsProbe }));
vi.mock("./screens/Palette", async () => ({ default: (await import("./test/screenStubs")).stub("palette") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiSettingsStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).stub("workspace-menu") }));

import App from "./App";
import { atPhoneWidth, resetWidth } from "./test/device";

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

function primeApi() {
  api.connect.mockResolvedValue({ url: "http://localhost", token: "t" });
  api.loadWorkspace.mockResolvedValue({ workspaces: [workspace], workspace, projects: [], agents: [] });
  // Two tasks in review: two Inbox items.
  api.loadWorkspaceIssues.mockResolvedValue([task(1, "in_review"), task(2, "in_review")]);
  api.loadDoneIssueCount.mockResolvedValue(0);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(null);
  api.loadSkills.mockResolvedValue([]);
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadOpenPullRequestCount.mockResolvedValue(3);
  api.savedRemote.mockReturnValue(null);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

async function boot() {
  render(<App />);
  await screen.findByTestId("screen-tasks");
}

function menu(id: string) {
  act(() => {
    window.dispatchEvent(new CustomEvent("hulahoop:menu", { detail: id }));
  });
}

const tabBar = () => screen.getByRole("navigation", { name: "Tabs" });
const tabs = () => within(tabBar()).getAllByRole("button");
const tab = (name: string | RegExp) => within(tabBar()).getByRole("button", { name });
const settings = () => screen.getByTestId("screen-settings");

beforeEach(() => {
  localStorage.clear();
  primeApi();
});
afterEach(() => resetWidth());

describe("App on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("marks the page as a phone and draws no rail", async () => {
    await boot();
    expect(document.documentElement.dataset.device).toBe("phone");
    expect(document.querySelector(".rail")).toBeNull();
  });

  it("has a tab bar with Inbox, Tasks, Pull requests, Cost and Settings, in that order", async () => {
    await boot();
    await waitFor(() => expect(tab("Inbox, 2")).toBeTruthy());
    await waitFor(() => expect(tab("Pull requests, 3")).toBeTruthy());
    expect(tabs().map((button) => button.getAttribute("aria-label"))).toEqual([
      "Inbox, 2",
      "Tasks",
      "Pull requests, 3",
      "Cost control",
      "Settings",
    ]);
  });

  it("shows the Inbox and Pull requests counts as pips, and no other", async () => {
    await boot();
    await waitFor(() => expect(tab("Inbox, 2").querySelector(".pip")?.textContent).toBe("2"));
    await waitFor(() => expect(tab("Pull requests, 3").querySelector(".pip")?.textContent).toBe("3"));
    expect(tabBar().querySelectorAll(".pip")).toHaveLength(2);
  });

  it("opens Tasks first, marked as the page", async () => {
    await boot();
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
  });

  it("shows the screen of the picked tab and marks it as the page", async () => {
    await boot();
    await userEvent.click(tab(/^Pull requests/));
    expect(screen.getByTestId("screen-prs")).toBeTruthy();
    expect(tab(/^Pull requests/).getAttribute("aria-current")).toBe("page");
    expect(tab("Tasks").hasAttribute("aria-current")).toBe(false);

    await userEvent.click(tab("Cost control"));
    expect(screen.getByTestId("screen-cost")).toBeTruthy();
    expect(tab("Cost control").getAttribute("aria-current")).toBe("page");

    await userEvent.click(tab(/^Inbox/));
    expect(screen.getByTestId("screen-inbox")).toBeTruthy();
    expect(tab(/^Inbox/).getAttribute("aria-current")).toBe("page");
  });

  it("still renders Lumi", async () => {
    await boot();
    expect(screen.getByTestId("lumi")).toBeTruthy();
  });

  it("opens the phone's Settings screen from its tab", async () => {
    await boot();
    await userEvent.click(tab("Settings"));
    expect(settings().dataset.phoneSettings).toBe("yes");
    expect(tab("Settings").getAttribute("aria-current")).toBe("page");
  });

  it("signing out from Settings closes it and shows the connect screen", async () => {
    await boot();
    await userEvent.click(tab("Settings"));
    await userEvent.click(within(settings()).getByRole("button", { name: "Sign out" }));
    expect(await screen.findByTestId("screen-connect")).toBeTruthy();
    expect(screen.queryByTestId("screen-settings")).toBeNull();
  });

  it("closes Settings when another tab is picked, and shows that tab", async () => {
    await boot();
    await userEvent.click(tab("Settings"));
    expect(settings()).toBeTruthy();
    await userEvent.click(tab("Inbox, 2"));
    expect(screen.queryByTestId("screen-settings")).toBeNull();
    expect(screen.getByTestId("screen-inbox")).toBeTruthy();
    expect(tab("Inbox, 2").getAttribute("aria-current")).toBe("page");
  });

  it("closes Settings when Tasks is picked", async () => {
    await boot();
    await userEvent.click(tab("Settings"));
    await userEvent.click(tab("Tasks"));
    expect(screen.queryByTestId("screen-settings")).toBeNull();
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
  });

  it("a link that asks for Workspace settings opens the phone's Settings screen", async () => {
    await boot();
    await userEvent.click(screen.getByRole("button", { name: "Lumi settings" }));
    expect(settings().dataset.phoneSettings).toBe("yes");
  });

  it("goes to Tasks for a screen the phone does not have", async () => {
    await boot();
    await userEvent.click(tab("Cost control"));
    menu("go.milestones");
    await waitFor(() => expect(screen.getByTestId("screen-tasks")).toBeTruthy());
    expect(screen.queryByTestId("screen-milestones")).toBeNull();
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
  });
});

const lumi = () => screen.getByTestId("lumi");
const tabBarShown = () => screen.queryByRole("navigation", { name: "Tabs" }) !== null;

describe("Lumi on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("opens full screen with Back to the tab it was opened from, and hides the tab bar", async () => {
    await boot();
    await userEvent.click(screen.getByRole("button", { name: "Lumi open" }));
    expect(lumi().dataset.open).toBe("yes");
    expect(lumi().dataset.back).toBe("Tasks");
    expect(tabBarShown()).toBe(false);
  });

  it("names the tab it was opened from", async () => {
    await boot();
    await userEvent.click(tab("Cost control"));
    await userEvent.click(screen.getByRole("button", { name: "Lumi open" }));
    expect(lumi().dataset.back).toBe("Cost control");
  });

  it("returns from Back to the same tab, with the tab bar back", async () => {
    await boot();
    await userEvent.click(tab("Cost control"));
    await userEvent.click(screen.getByRole("button", { name: "Lumi open" }));
    await userEvent.click(screen.getByRole("button", { name: "Lumi back" }));
    expect(lumi().dataset.open).toBe("no");
    expect(tabBarShown()).toBe(true);
    expect(tab("Cost control").getAttribute("aria-current")).toBe("page");
    expect(screen.getByTestId("screen-cost")).toBeTruthy();
  });

  it("closes when it opens a task, so the task is not opened underneath it, and names Tasks for an open task", async () => {
    await boot();
    await userEvent.click(screen.getByRole("button", { name: "Lumi open" }));
    await userEvent.click(screen.getByRole("button", { name: "Lumi opens task t1" }));
    expect(lumi().dataset.open).toBe("no");
    expect(tabBarShown()).toBe(true);
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
    await userEvent.click(screen.getByRole("button", { name: "Lumi open" }));
    expect(lumi().dataset.back).toBe("Tasks");
  });
});

describe("screens not on iPhone cannot be reached", () => {
  beforeEach(() => atPhoneWidth());

  const missing = ["agents", "milestones", "artifacts", "routines", "projects", "skills", "workflow", "connectors", "activity"];

  it.each(missing)("go.%s ends on Tasks, with the Tasks tab current", async (name) => {
    await boot();
    await userEvent.click(tab("Cost control"));
    menu(`go.${name}`);
    expect(screen.queryByTestId(`screen-${name}`)).toBeNull();
    await waitFor(() => expect(screen.getByTestId("screen-tasks")).toBeTruthy());
    expect(screen.queryByTestId(`screen-${name}`)).toBeNull();
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
  });

  it("a routine opened from Lumi ends on Tasks", async () => {
    await boot();
    await userEvent.click(tab("Cost control"));
    await userEvent.click(screen.getByRole("button", { name: "Lumi opens routine r2" }));
    await waitFor(() => expect(screen.getByTestId("screen-tasks")).toBeTruthy());
    expect(screen.queryByTestId("screen-routines")).toBeNull();
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
  });

  it("an artifact opened from Lumi ends on Tasks", async () => {
    await boot();
    await userEvent.click(tab("Cost control"));
    await userEvent.click(screen.getByRole("button", { name: "Lumi opens artifact a1" }));
    await waitFor(() => expect(screen.getByTestId("screen-tasks")).toBeTruthy());
    expect(screen.queryByTestId("screen-artifacts")).toBeNull();
    expect(tab("Tasks").getAttribute("aria-current")).toBe("page");
  });
});

// Read through a glob, so the module's absence fails these tests and not the file.
const swipeModule = import.meta.glob<{ installSwipeBack: () => () => void }>("./swipeBack.ts", { eager: true })["./swipeBack.ts"];

describe("a swipe from the left edge on a tab screen", () => {
  beforeEach(() => atPhoneWidth());

  const swipeFromEdge = () => {
    fireEvent.touchStart(document.body, { touches: [{ clientX: 6, clientY: 400 }] });
    fireEvent.touchEnd(document.body, { changedTouches: [{ clientX: 180, clientY: 405 }] });
  };

  it.each([
    ["Tasks", "tasks"],
    ["Cost control", "cost"],
    [/^Pull requests/, "prs"],
    [/^Inbox/, "inbox"],
  ] as const)("does nothing on %s: same screen, same tab", async (name, id) => {
    expect(swipeModule, "src/swipeBack.ts").toBeTruthy();
    const stop = swipeModule.installSwipeBack();
    try {
      await boot();
      await userEvent.click(tab(name));
      swipeFromEdge();
      expect(screen.getByTestId(`screen-${id}`)).toBeTruthy();
      expect(tab(name).getAttribute("aria-current")).toBe("page");
      expect(lumi().dataset.open).toBe("no");
    } finally {
      stop();
    }
  });
});

describe("App at the Mac width", () => {
  it("draws the rail with its 13 rows and no tab bar", async () => {
    await boot();
    expect(document.documentElement.dataset.device).toBe("desktop");
    expect(document.querySelectorAll(".rail nav button")).toHaveLength(13);
    expect(screen.queryByRole("navigation", { name: "Tabs" })).toBeNull();
  });

  it("still offers the Workspace tab in Settings, and opens it when asked", async () => {
    await boot();
    menu("settings");
    expect(settings().dataset.workspaceTab).toBe("yes");
    expect(settings().dataset.initialTab).toBe("personal");
  });

  it("opens Workspace settings from a link that asks for them", async () => {
    await boot();
    await userEvent.click(screen.getByRole("button", { name: "Lumi settings" }));
    expect(settings().dataset.initialTab).toBe("workspace");
    expect(settings().dataset.workspaceTab).toBe("yes");
  });

  it("opens Lumi with no Back and keeps the rail", async () => {
    await boot();
    await userEvent.click(screen.getByRole("button", { name: "Lumi open" }));
    expect(lumi().dataset.open).toBe("yes");
    expect(lumi().dataset.back).toBe("");
    expect(document.querySelector(".rail")).toBeTruthy();
  });

  it("still goes to Milestones", async () => {
    await boot();
    menu("go.milestones");
    expect(screen.getByTestId("screen-milestones")).toBeTruthy();
  });

  it("switches to the phone layout when the window narrows, and back", async () => {
    await boot();
    act(() => atPhoneWidth());
    expect(document.documentElement.dataset.device).toBe("phone");
    expect(screen.getByRole("navigation", { name: "Tabs" })).toBeTruthy();
    act(() => resetWidth());
    await waitFor(() => expect(document.documentElement.dataset.device).toBe("desktop"));
    expect(document.querySelector(".rail")).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Tabs" })).toBeNull();
  });
});
