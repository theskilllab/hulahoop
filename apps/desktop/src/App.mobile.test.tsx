/**
 * The page under the mobile shell, which registers `shell_info`,
 * `set_dock_badge` and `push_environment` and loads the notifications plugin:
 * App must call no other command, so no updater banner, no local server, no
 * menu, tray, sound or traffic lights. Screens are stand-ins, as in
 * App.menu.test.tsx.
 */
import { act, render, screen } from "@testing-library/react";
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
vi.mock("./screens/PhoneSettings", async () => ({ default: (await import("./test/screenStubs")).stub("settings") }));
vi.mock("./screens/Palette", async () => ({ default: (await import("./test/screenStubs")).stub("palette") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", async () => ({ default: (await import("./test/screenStubs")).stub("workspace-menu") }));

import App from "./App";
import { loadShell, shellKind } from "./shell";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

const workspace = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };
const SAVED = { url: "https://hulahoop.example", token: "t" };

/** Every command but `shell_info`, in the order the page asked for it. */
let asked: string[] = [];

/** What the mobile shell has besides `shell_info`: the icon's badge, the APNs host and the notifications plugin. */
const MOBILE_COMMAND = /^(set_dock_badge|push_environment|plugin:notifications\|.+)$/;
const desktopAsked = () => asked.filter((command) => !MOBILE_COMMAND.test(command));

/** The mobile shell: it knows `shell_info` and refuses everything else, as Tauri does. */
function installMobileShell(): Bridge {
  const bridge: Bridge = {
    invoke: vi.fn((command: string) => {
      if (command === "shell_info") return Promise.resolve({ kind: "mobile" });
      asked.push(command);
      return Promise.reject(new Error(`Command ${command} not found`));
    }),
  };
  shellWindow.__TAURI_INTERNALS__ = bridge;
  return bridge;
}

function primeApi() {
  api.connect.mockResolvedValue({ url: SAVED.url, token: SAVED.token, dataDir: "", label: "hulahoop.example" });
  api.loadWorkspace.mockResolvedValue({ workspaces: [workspace], workspace, projects: [], agents: [] });
  api.loadWorkspaceIssues.mockResolvedValue([]);
  api.loadDoneIssueCount.mockResolvedValue(0);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockResolvedValue(null);
  api.loadSkills.mockResolvedValue([]);
  api.loadRecentRuns.mockResolvedValue([]);
  api.loadOpenPullRequestCount.mockResolvedValue(0);
  api.savedRemote.mockReturnValue(SAVED);
  api.signOut.mockResolvedValue(undefined);
  api.gql.mockResolvedValue({});
}

/** Lets every effect and the promises they started settle. */
async function settle() {
  for (let i = 0; i < 5; i += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  }
}

beforeEach(async () => {
  localStorage.clear();
  asked = [];
  primeApi();
  installMobileShell();
  await loadShell();
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("App under the mobile shell", () => {
  it("knows it is on a phone", () => {
    expect(shellKind()).toBe("mobile");
  });

  it("calls no desktop command and offers no update with a saved server", async () => {
    render(<App />);
    await screen.findByTestId("screen-tasks");
    await settle();
    expect(desktopAsked()).toEqual([]);
    expect(document.querySelector(".update-banner")).toBeNull();
  });

  it("opens on the sign-in screen without trying a local server when no server is saved", async () => {
    api.savedRemote.mockReturnValue(null);
    render(<App />);
    await screen.findByTestId("screen-connect");
    await settle();
    expect(api.connect).not.toHaveBeenCalled();
    expect(api.loadWorkspace).not.toHaveBeenCalled();
    expect(screen.getByTestId("screen-connect")).toBeTruthy();
    expect(desktopAsked()).toEqual([]);
  });
});
