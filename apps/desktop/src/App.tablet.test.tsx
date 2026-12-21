/**
 * App on an iPad: the mobile shell at 820 (portrait) and 1180 (landscape).
 * Contract of HUL-235 piece 1: a folding sidebar of five main rows and a
 * Workspace group of ten, Lumi and Settings as screens in the stage, and no
 * way to Workspace settings. Screens are stand-ins, as in App.phone.test.tsx.
 */
import { act, render, screen, waitFor, within } from "@testing-library/react";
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
vi.mock("./screens/Inbox", async () => ({ default: (await import("./test/screenStubs")).linkingSettings("inbox") }));
vi.mock("./screens/Artifacts", async () => ({ default: (await import("./test/screenStubs")).stub("artifacts") }));
vi.mock("./screens/Agents", async () => ({ default: (await import("./test/screenStubs")).stub("agents") }));
vi.mock("./screens/Skills", async () => ({ default: (await import("./test/screenStubs")).stub("skills") }));
vi.mock("./screens/Routines", async () => ({ default: (await import("./test/screenStubs")).RoutinesReportStub }));
vi.mock("./screens/Workflow", async () => ({ default: (await import("./test/screenStubs")).stub("workflow") }));
vi.mock("./screens/Connectors", async () => ({ Connectors: (await import("./test/screenStubs")).stub("connectors") }));
vi.mock("./screens/Cost", async () => ({ default: (await import("./test/screenStubs")).stub("cost") }));
vi.mock("./screens/PullRequests", async () => ({ default: (await import("./test/screenStubs")).linkingSettings("prs") }));
vi.mock("./screens/Connect", async () => ({ default: (await import("./test/screenStubs")).stub("connect") }));
vi.mock("./screens/Settings", async () => ({ default: (await import("./test/screenStubs")).SettingsDialogProbe }));
vi.mock("./screens/PhoneSettings", async () => ({ default: (await import("./test/screenStubs")).TabletSettingsProbe }));
vi.mock("./screens/Palette", async () => ({ default: (await import("./test/screenStubs")).stub("palette") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiScreenStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).WorkspaceMenuStub }));

import App from "./App";
import { loadShell } from "./shell";
import { atWidth, PHONE_WIDTH, resetWidth, TABLET_WIDE, TABLET_WIDTH } from "./test/device";
import { installMobileShell, removeShell } from "./test/mobileShell";

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };
const SAVED = { url: "https://hulahoop.example", token: "t" };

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
  api.connect.mockResolvedValue({ url: SAVED.url, token: SAVED.token, dataDir: "", label: "hulahoop.example" });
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
  api.savedRemote.mockReturnValue(SAVED);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

async function boot(width: number = TABLET_WIDE) {
  atWidth(width);
  const view = render(<App />);
  await screen.findByTestId("screen-tasks");
  return view;
}

function menu(id: string) {
  act(() => {
    window.dispatchEvent(new CustomEvent("hulahoop:menu", { detail: id }));
  });
}

const MAIN = ["Inbox, 2", "Tasks", "Lumi, 4", "Pull requests, 3", "Cost control"];
const WORKSPACE = ["Projects", "Milestones", "Artifacts", "Agents", "Skills", "Routines", "Workflow", "Activity", "Connectors", "Settings"];

const rail = () => document.querySelector("aside.tablet-rail") as HTMLElement | null;
const mainNav = () => screen.getByRole("navigation", { name: "Main" });
const group = () => screen.getByRole("group", { name: "Workspace" });
const rowName = (button: HTMLElement) => button.getAttribute("aria-label") ?? button.getAttribute("title") ?? button.textContent?.trim();
const rows = (scope: HTMLElement) => within(scope).getAllByRole("button");
const row = (name: string | RegExp) => within(rail()!).getByRole("button", { name });
const current = () =>
  [...rows(mainNav()), ...rows(group())].filter((button) => button.getAttribute("aria-current") === "page").map(rowName);
const shell = () => document.querySelector(".shell") as HTMLElement;
const lumi = () => screen.queryByTestId("lumi");
const stage = () => document.querySelector("main.stage") as HTMLElement;
const tabBar = () => screen.queryByRole("navigation", { name: "Tabs" });
const settingsScreen = () => screen.queryByTestId("screen-settings");
const settingsDialog = () => screen.queryByTestId("settings-dialog");

beforeEach(async () => {
  localStorage.clear();
  primeApi();
  installMobileShell();
  await loadShell();
});
afterEach(() => {
  resetWidth();
  removeShell();
});

describe.each([
  ["portrait", TABLET_WIDTH],
  ["landscape", TABLET_WIDE],
])("App on an iPad in %s", (_, width) => {
  it("is laid out as a tablet, with the sidebar and no tab bar, Mac rail or Lumi pill", async () => {
    await boot(width);
    expect(document.documentElement.dataset.device).toBe("tablet");
    expect(rail()).toBeTruthy();
    expect(shell().classList.contains("tablet")).toBe(true);
    expect(tabBar()).toBeNull();
    expect(document.querySelector(".rail")).toBeNull();
    expect(document.querySelector(".as-pill")).toBeNull();
    expect(screen.queryByRole("button", { name: "Lumi pill" })).toBeNull();
  });

  it("shows the five main rows, then the Workspace group of ten with Settings last", async () => {
    await boot(width);
    await waitFor(() => expect(rows(mainNav()).map(rowName)).toEqual(MAIN));
    expect(rows(group()).map(rowName)).toEqual(WORKSPACE);
    expect(mainNav().compareDocumentPosition(group()) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(rail()!.contains(mainNav())).toBe(true);
    expect(rail()!.contains(group())).toBe(true);
  });

  it("opens on Tasks, marked as the page", async () => {
    await boot(width);
    expect(current()).toEqual(["Tasks"]);
  });
});

describe("folding the sidebar", () => {
  const folded = () => shell().classList.contains("rail-folded");

  it("starts folded at 820", async () => {
    await boot(TABLET_WIDTH);
    expect(folded()).toBe(true);
    expect(rail()!.hasAttribute("data-folded")).toBe(true);
    expect(screen.getByRole("button", { name: "Unfold sidebar" }).getAttribute("aria-expanded")).toBe("false");
  });

  it("starts open at 1180", async () => {
    await boot(TABLET_WIDE);
    expect(folded()).toBe(false);
    expect(screen.getByRole("button", { name: "Fold sidebar" }).getAttribute("aria-expanded")).toBe("true");
  });

  it("follows a resize across 1000 before the button is pressed", async () => {
    await boot(TABLET_WIDTH);
    act(() => atWidth(TABLET_WIDE));
    await waitFor(() => expect(folded()).toBe(false));
    act(() => atWidth(TABLET_WIDTH));
    await waitFor(() => expect(folded()).toBe(true));
  });

  it("flips from the button, and then a resize across 1000 no longer changes it", async () => {
    await boot(TABLET_WIDE);
    await userEvent.click(screen.getByRole("button", { name: "Fold sidebar" }));
    expect(folded()).toBe(true);
    act(() => atWidth(TABLET_WIDTH));
    act(() => atWidth(TABLET_WIDE));
    expect(folded()).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Unfold sidebar" }));
    expect(folded()).toBe(false);
    act(() => atWidth(TABLET_WIDTH));
    expect(folded()).toBe(false);
  });

  it("stores nothing: a fresh mount follows the width again", async () => {
    const first = await boot(TABLET_WIDTH);
    await userEvent.click(screen.getByRole("button", { name: "Unfold sidebar" }));
    expect(folded()).toBe(false);
    first.unmount();
    expect(localStorage.getItem("hulahoop.rail")).toBeNull();
    await boot(TABLET_WIDTH);
    expect(folded()).toBe(true);
  });
});

describe("the sidebar's rows", () => {
  const screens: [string | RegExp, string][] = [
    [/^Inbox/, "inbox"],
    ["Tasks", "tasks"],
    [/^Pull requests/, "prs"],
    ["Cost control", "cost"],
    ["Projects", "projects"],
    ["Milestones", "milestones"],
    ["Artifacts", "artifacts"],
    ["Agents", "agents"],
    ["Skills", "skills"],
    ["Routines", "routines"],
    ["Workflow", "workflow"],
    ["Activity", "activity"],
    ["Connectors", "connectors"],
  ];

  it.each(screens)("%s shows its screen and is marked the page", async (name, id) => {
    await boot();
    await userEvent.click(row(name === "Tasks" ? "Cost control" : "Tasks"));
    await userEvent.click(row(name));
    expect(within(stage()).getByTestId(`screen-${id}`)).toBeTruthy();
    expect(row(name).getAttribute("aria-current")).toBe("page");
    expect(current()).toHaveLength(1);
  });

  it("Lumi's row shows Lumi in the stage, as a screen, and marks Lumi", async () => {
    await boot();
    await userEvent.click(row(/^Lumi/));
    expect(lumi()).toBeTruthy();
    expect(stage().contains(lumi())).toBe(true);
    expect(lumi()!.dataset.screen).toBe("yes");
    expect(lumi()!.dataset.back).toBe("");
    expect(current()).toEqual([expect.stringMatching(/^Lumi/)]);
    expect(screen.queryByTestId("screen-tasks")).toBeNull();
  });

  it("leaving Lumi for another row takes it off the stage", async () => {
    await boot();
    await userEvent.click(row(/^Lumi/));
    await userEvent.click(row("Cost control"));
    expect(lumi()).toBeNull();
    expect(screen.getByTestId("screen-cost")).toBeTruthy();
  });

  it("Settings' row shows the Settings screen in the stage, and marks Settings", async () => {
    await boot();
    await userEvent.click(row("Settings"));
    expect(settingsScreen()).toBeTruthy();
    expect(stage().contains(settingsScreen())).toBe(true);
    expect(settingsScreen()!.dataset.tablet).toBe("yes");
    expect(current()).toEqual(["Settings"]);
  });

  it("an open task marks Tasks", async () => {
    await boot();
    await userEvent.click(row(/^Lumi/));
    await userEvent.click(screen.getByRole("button", { name: "Lumi opens task t1" }));
    expect(lumi()).toBeNull();
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
    expect(current()).toEqual(["Tasks"]);
  });

  it("gives Lumi the last screen that was not Lumi as what the person looks at", async () => {
    await boot();
    await userEvent.click(row("Cost control"));
    await userEvent.click(row(/^Lumi/));
    expect(lumi()!.dataset.context).toBe("cost");
  });

  it("a routine's Open report goes to the Lumi screen with the report", async () => {
    await boot();
    await userEvent.click(row("Routines"));
    await userEvent.click(screen.getByRole("button", { name: "Open report m7" }));
    expect(lumi()).toBeTruthy();
    expect(lumi()!.dataset.focus).toBe("m7");
    expect(current()).toEqual([expect.stringMatching(/^Lumi/)]);
  });
});

describe("Workspace settings cannot be reached on an iPad", () => {
  /** Settings, as a screen: the personal one, and never the dialog with its Workspace tab. */
  const personalOnly = () => {
    expect(settingsScreen()).toBeTruthy();
    expect(settingsScreen()!.dataset.tablet).toBe("yes");
    expect(settingsDialog()).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Workspace settings" })).toBeNull();
  };

  it("from the Settings row", async () => {
    await boot();
    await userEvent.click(row("Settings"));
    personalOnly();
  });

  it("from the workspace menu's Settings", async () => {
    await boot();
    const footerButton = rail()!.querySelector<HTMLElement>('button[aria-haspopup="menu"]');
    expect(footerButton, "the workspace button at the sidebar's end").toBeTruthy();
    await userEvent.click(footerButton!);
    await userEvent.click(screen.getByRole("button", { name: "Workspace menu Settings" }));
    personalOnly();
    expect(current()).toEqual(["Settings"]);
  });

  it("from Inbox's settings link", async () => {
    await boot();
    await userEvent.click(row(/^Inbox/));
    await userEvent.click(screen.getByRole("button", { name: "Settings link on inbox" }));
    personalOnly();
  });

  it("from Pull requests' settings link", async () => {
    await boot();
    await userEvent.click(row(/^Pull requests/));
    await userEvent.click(screen.getByRole("button", { name: "Settings link on prs" }));
    expect(settingsDialog()).toBeNull();
    // The link may be left out on a tablet, as on the phone; given, it opens the personal screen.
    if (settingsScreen()) personalOnly();
  });

  it("from a request for the Workspace tab: Lumi gets no settings link, and asking opens no dialog", async () => {
    await boot();
    await userEvent.click(row(/^Lumi/));
    expect(lumi()!.dataset.settingsLink).toBe("no");
    await userEvent.click(screen.getByRole("button", { name: "Lumi settings" }));
    expect(settingsDialog()).toBeNull();
  });

  it("from the Settings menu command", async () => {
    await boot();
    menu("settings");
    personalOnly();
  });
});

describe("widening a phone to an iPad", () => {
  it("with Settings open shows the Settings screen, never the dialog", async () => {
    await boot(PHONE_WIDTH);
    await userEvent.click(within(tabBar()!).getByRole("button", { name: "Settings" }));
    expect(settingsScreen()!.dataset.tablet).toBe("no");
    act(() => atWidth(TABLET_WIDTH));
    await waitFor(() => expect(settingsScreen()?.dataset.tablet).toBe("yes"));
    expect(settingsDialog()).toBeNull();
    expect(current()).toEqual(["Settings"]);
  });
});

describe("narrowing an iPad to a phone", () => {
  it.each([
    ["Lumi", /^Lumi/],
    ["Settings", "Settings"],
  ] as const)("from the %s view lands on Tasks with the tab bar", async (_, name) => {
    await boot();
    await userEvent.click(row(name));
    act(() => atWidth(PHONE_WIDTH));
    await waitFor(() => expect(document.documentElement.dataset.device).toBe("phone"));
    await waitFor(() => expect(screen.getByTestId("screen-tasks")).toBeTruthy());
    expect(tabBar()).toBeTruthy();
    expect(within(tabBar()!).getByRole("button", { name: "Tasks" }).getAttribute("aria-current")).toBe("page");
    expect(rail()).toBeNull();
    expect(settingsScreen()).toBeNull();
  });
});
