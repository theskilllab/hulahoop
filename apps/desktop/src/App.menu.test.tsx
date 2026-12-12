/**
 * The macOS menu's commands, as the page runs them: a native menu click
 * arrives as a `hulahoop:menu` window event, and in a browser tab the same
 * shortcuts arrive as key presses. Screens are stand-ins, so these tests watch
 * only what App itself decides: which view is current, which overlay is open.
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
vi.mock("./screens/Palette", async () => ({ default: (await import("./test/screenStubs")).stub("palette") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).stub("workspace-menu") }));

import App from "./App";
import { applyTheme, THEMES } from "./theme";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };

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

function press(key: string, mods: { meta?: boolean; alt?: boolean; shift?: boolean } = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key,
    metaKey: mods.meta ?? true,
    altKey: mods.alt ?? false,
    shiftKey: mods.shift ?? false,
    bubbles: true,
    cancelable: true,
  });
  act(() => {
    window.dispatchEvent(event);
  });
  return event;
}

/** The sidebar entry marked as the current page. */
function current(): string | null {
  return document.querySelector("nav [aria-current='page']")?.textContent ?? null;
}

async function boot() {
  render(<App />);
  await screen.findByTestId("screen-tasks");
}

const collapsed = () => document.querySelector(".shell")?.classList.contains("collapsed") ?? false;
const lumiOpen = () => screen.getByTestId("lumi").dataset.open === "yes";

function themeMenuCalls(bridge: Bridge) {
  return bridge.invoke.mock.calls.filter(([command]) => command === "set_theme_menu");
}

/** The theme the shell was last told to check, or null if it was never told. */
function checkedTheme(bridge: Bridge): string | null {
  const last = themeMenuCalls(bridge).at(-1);
  return last ? (last[1] as { current: string }).current : null;
}

beforeEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset.palette;
  delete document.documentElement.dataset.theme;
  delete shellWindow.__TAURI_INTERNALS__;
  primeApi();
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
  document.querySelectorAll("dialog[data-test-blocker]").forEach((node) => node.remove());
});

describe("menu commands under the desktop shell", () => {
  it("goes to each Go destination", async () => {
    withShell();
    await boot();
    const go: [string, string][] = [
      ["go.inbox", "inbox"],
      ["go.projects", "projects"],
      ["go.milestones", "milestones"],
      ["go.artifacts", "artifacts"],
      ["go.agents", "agents"],
      ["go.cost", "cost"],
      ["go.prs", "prs"],
      ["go.activity", "activity"],
      ["go.skills", "skills"],
      ["go.routines", "routines"],
      ["go.workflow", "workflow"],
      ["go.connectors", "connectors"],
      ["go.tasks", "tasks"],
    ];
    for (const [id, name] of go) {
      menu(id);
      expect(screen.getByTestId(`screen-${name}`), id).toBeTruthy();
    }
  });

  it("closes the palette when going somewhere", async () => {
    withShell();
    await boot();
    menu("view.search");
    expect(screen.getByTestId("screen-palette")).toBeTruthy();
    menu("go.agents");
    expect(screen.queryByTestId("screen-palette")).toBeNull();
    expect(current()).toContain("Agents");
  });

  it("toggles Search, Ask Lumi and the sidebar once per command", async () => {
    withShell();
    await boot();
    menu("view.search");
    expect(screen.getByTestId("screen-palette")).toBeTruthy();
    menu("view.search");
    expect(screen.queryByTestId("screen-palette")).toBeNull();

    expect(lumiOpen()).toBe(false);
    menu("view.lumi");
    expect(lumiOpen()).toBe(true);
    menu("view.lumi");
    expect(lumiOpen()).toBe(false);

    expect(collapsed()).toBe(false);
    menu("view.sidebar");
    expect(collapsed()).toBe(true);
    expect(localStorage.getItem("hulahoop.rail")).toBe("collapsed");
    menu("view.sidebar");
    expect(collapsed()).toBe(false);
    expect(localStorage.getItem("hulahoop.rail")).toBe("expanded");
  });

  it("opens Settings, New Task and New Artifact", async () => {
    withShell();
    await boot();
    menu("new.task");
    expect(screen.getByTestId("screen-new-task")).toBeTruthy();
    menu("new.artifact");
    expect(screen.getByTestId("screen-new-artifact")).toBeTruthy();
    menu("settings");
    expect(screen.getByTestId("screen-settings")).toBeTruthy();
  });

  it("lands New Project… on Projects with its create dialog requested once", async () => {
    withShell();
    await boot();
    menu("new.project");
    expect(current()).toContain("Projects");
    // The screen handled the request, so App has cleared it.
    await waitFor(() => expect(screen.getByTestId("screen-projects").dataset.create).toBe("no"));
    menu("go.tasks");
    menu("go.projects");
    expect(screen.getByTestId("screen-projects").dataset.create).toBe("no");
  });

  it("lands New Milestone… on Milestones with its create dialog requested once", async () => {
    withShell();
    await boot();
    menu("new.milestone");
    expect(current()).toContain("Milestones");
    await waitFor(() => expect(screen.getByTestId("screen-milestones").dataset.create).toBe("no"));
    menu("go.tasks");
    menu("go.milestones");
    expect(screen.getByTestId("screen-milestones").dataset.create).toBe("no");
  });

  it("asks the screen to create when New Project… arrives", async () => {
    withShell();
    await boot();
    // act() renders the request and clears it before an observer callback runs,
    // so the "yes" is read from the attribute's old value in the records.
    const seen: string[] = [];
    const observer = new MutationObserver((records) => {
      for (const record of records) {
        if (record.attributeName === "data-create" && record.oldValue) seen.push(record.oldValue);
      }
    });
    observer.observe(document.body, { subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ["data-create"] });
    menu("new.project");
    await waitFor(() => expect(screen.getByTestId("screen-projects").dataset.create).toBe("no"));
    observer.disconnect();
    expect(seen).toContain("yes");
  });

  it("ignores New and Go commands while a dialog is open", async () => {
    withShell();
    await boot();
    const blocker = document.createElement("dialog");
    blocker.setAttribute("open", "");
    blocker.dataset.testBlocker = "";
    document.body.appendChild(blocker);
    menu("new.task");
    menu("new.artifact");
    menu("new.project");
    menu("new.milestone");
    menu("go.inbox");
    expect(screen.queryByTestId("screen-new-task")).toBeNull();
    expect(screen.queryByTestId("screen-new-artifact")).toBeNull();
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
  });

  it("changes nothing but the theme while Settings is open", async () => {
    const bridge = withShell();
    await boot();
    menu("settings");
    expect(screen.getByTestId("screen-settings")).toBeTruthy();
    for (const id of [
      "go.inbox",
      "go.connectors",
      "new.task",
      "new.artifact",
      "new.project",
      "new.milestone",
      "view.search",
      "view.lumi",
      "view.sidebar",
    ]) {
      menu(id);
    }
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
    expect(screen.queryByTestId("screen-new-task")).toBeNull();
    expect(screen.queryByTestId("screen-new-artifact")).toBeNull();
    expect(screen.queryByTestId("screen-palette")).toBeNull();
    expect(lumiOpen()).toBe(false);
    expect(collapsed()).toBe(false);
    expect(screen.getByTestId("screen-settings")).toBeTruthy();

    const before = themeMenuCalls(bridge).length;
    menu("theme:latte");
    expect(document.documentElement.dataset.palette).toBe("latte");
    await waitFor(() => expect(themeMenuCalls(bridge).length).toBeGreaterThan(before));
  });

  it("ignores every command but a theme until the workspace is on screen", async () => {
    withShell();
    let finish: (value: unknown) => void = () => {};
    api.loadWorkspace.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    render(<App />);
    await screen.findByTestId("screen-connect");
    menu("go.inbox");
    menu("new.task");
    menu("view.lumi");
    menu("theme:frappe");
    expect(document.documentElement.dataset.palette).toBe("frappe");
    await act(async () => {
      finish({ workspaces: [workspace], workspace, projects: [], agents: [] });
    });
    await screen.findByTestId("screen-tasks");
    expect(screen.queryByTestId("screen-new-task")).toBeNull();
    expect(lumiOpen()).toBe(false);
  });
});

describe("the Theme submenu", () => {
  it("is filled on mount with every theme and the current one", async () => {
    localStorage.setItem("hh-palette", "rose-moon");
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(checkedTheme(bridge)).toBe("rose-moon"));
    const [, args] = themeMenuCalls(bridge).at(-1)!;
    expect((args as { themes: { id: string }[] }).themes.map((theme) => theme.id)).toEqual(THEMES.map((theme) => theme.id));
  });

  it("repaints the app and moves the check mark when a theme is picked", async () => {
    const bridge = withShell();
    await boot();
    menu("theme:mocha");
    expect(document.documentElement.dataset.palette).toBe("mocha");
    expect(localStorage.getItem("hh-palette")).toBe("mocha");
    await waitFor(() => expect(checkedTheme(bridge)).toBe("mocha"));
  });

  it("re-syncs even when the picked theme is unknown or already current", async () => {
    localStorage.setItem("hh-palette", "latte");
    const bridge = withShell();
    await boot();
    await waitFor(() => expect(themeMenuCalls(bridge).length).toBeGreaterThan(0));
    let before = themeMenuCalls(bridge).length;
    menu("theme:latte");
    await waitFor(() => expect(themeMenuCalls(bridge).length).toBeGreaterThan(before));

    before = themeMenuCalls(bridge).length;
    menu("theme:no-such-theme");
    await waitFor(() => expect(themeMenuCalls(bridge).length).toBeGreaterThan(before));
    expect(localStorage.getItem("hh-palette")).toBe("latte");
    expect(checkedTheme(bridge)).toBe("latte");
  });

  it("follows a theme picked in Settings", async () => {
    const bridge = withShell();
    await boot();
    act(() => applyTheme("macchiato"));
    await waitFor(() => expect(checkedTheme(bridge)).toBe("macchiato"));
  });
});

describe("shortcuts", () => {
  it("are left to the native menu under the shell", async () => {
    withShell();
    await boot();
    for (const [key, mods] of [
      ["k", {}],
      ["j", {}],
      ["n", {}],
      [",", {}],
      ["1", {}],
      ["s", { alt: true }],
    ] as const) {
      const event = press(key, mods);
      expect(event.defaultPrevented, key).toBe(false);
    }
    expect(screen.queryByTestId("screen-palette")).toBeNull();
    expect(lumiOpen()).toBe(false);
    expect(screen.queryByTestId("screen-new-task")).toBeNull();
    expect(screen.queryByTestId("screen-settings")).toBeNull();
    expect(collapsed()).toBe(false);
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
  });

  it("go to ⌘1–⌘9 in a browser tab", async () => {
    await boot();
    const order = ["Inbox", "Tasks", "Projects", "Milestones", "Artifacts", "Agents", "Cost control", "Pull requests", "Activity"];
    for (let n = 1; n <= 9; n += 1) {
      const event = press(String(n));
      expect(event.defaultPrevented).toBe(true);
      expect(current(), `⌘${n}`).toContain(order[n - 1]);
    }
  });

  it("run ⌘, ⌘K ⌘N ⌘J ⌥⌘S in a browser tab", async () => {
    await boot();
    expect(press("k").defaultPrevented).toBe(true);
    expect(screen.getByTestId("screen-palette")).toBeTruthy();
    press("k");
    expect(screen.queryByTestId("screen-palette")).toBeNull();

    press("j");
    expect(lumiOpen()).toBe(true);
    press("j");
    expect(lumiOpen()).toBe(false);

    press("s", { alt: true });
    expect(collapsed()).toBe(true);
    press("s", { alt: true });
    expect(collapsed()).toBe(false);

    press("n");
    expect(screen.getByTestId("screen-new-task")).toBeTruthy();

    press(",");
    expect(screen.getByTestId("screen-settings")).toBeTruthy();
  });

  it("are swallowed but do nothing while Settings is open in a browser tab", async () => {
    await boot();
    press(",");
    expect(screen.getByTestId("screen-settings")).toBeTruthy();
    expect(press("k").defaultPrevented).toBe(true);
    expect(press("2").defaultPrevented).toBe(true);
    press("1");
    expect(screen.queryByTestId("screen-palette")).toBeNull();
    expect(screen.getByTestId("screen-tasks")).toBeTruthy();
  });
});

describe("the Inbox count in the sidebar", () => {
  const task = (number: number, status: string, over: Record<string, unknown> = {}) => ({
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
    ...over,
  });
  const inboxTally = () => screen.getByRole("button", { name: /^Inbox/ }).querySelector(".tally")?.textContent ?? null;

  it("counts every item the Inbox lists", async () => {
    api.loadWorkspaceIssues.mockResolvedValue([
      task(1, "blocked", { pinnedComment: { id: "c1", author: "Architect", authorType: "agent", body: "?", pinned: true, createdAt: "" } }),
      task(2, "blocked"),
      task(3, "in_review"),
      task(4, "in_progress", { pinnedComment: { id: "c4", author: "Architect", authorType: "agent", body: "?", pinned: true, createdAt: "" } }),
      task(5, "todo"),
    ]);
    await boot();
    await waitFor(() => expect(inboxTally()).toBe("3"));
  });

  it("is absent when nothing waits", async () => {
    api.loadWorkspaceIssues.mockResolvedValue([task(1, "todo"), task(2, "in_progress")]);
    await boot();
    expect(inboxTally()).toBeNull();
  });
});
