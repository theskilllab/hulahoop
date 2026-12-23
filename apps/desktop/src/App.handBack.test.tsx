/**
 * A screen's hand-back after a workspace switch: the Skills screen's flush and
 * the Workflow screen's save can land after the person has moved to another
 * workspace. App must keep that workspace's own copy, so its screens never
 * start from (and save) the previous workspace's skills or document.
 * Screens are stand-ins that show the copy App gives them and keep the
 * callbacks App handed them, per workspace.
 */
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Skill, WorkflowDoc } from "./api";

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
const handed = vi.hoisted(() => ({
  onList: new Map<string, (list: Skill[]) => void>(),
  onSaved: new Map<string, (saved: WorkflowDoc) => void>(),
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
vi.mock("./screens/Skills", () => ({
  default: function SkillsProbe({
    workspaceId,
    appSkills,
    onList,
  }: {
    workspaceId: string;
    appSkills: Skill[] | null;
    onList?: (list: Skill[]) => void;
  }) {
    if (onList && !handed.onList.has(workspaceId)) handed.onList.set(workspaceId, onList);
    return <div data-testid="screen-skills" data-skills={appSkills ? appSkills.map((skill) => skill.id).join(",") : "none"} />;
  },
}));
vi.mock("./screens/Routines", async () => ({ default: (await import("./test/screenStubs")).stub("routines") }));
vi.mock("./screens/Workflow", () => ({
  default: function WorkflowProbe({
    workspaceId,
    appWorkflow,
    onSaved,
  }: {
    workspaceId: string;
    appWorkflow: WorkflowDoc | null;
    onSaved?: (saved: WorkflowDoc) => void;
  }) {
    if (onSaved && !handed.onSaved.has(workspaceId)) handed.onSaved.set(workspaceId, onSaved);
    return <div data-testid="screen-workflow" data-source={appWorkflow?.source ?? "none"} />;
  },
}));
vi.mock("./screens/Connectors", async () => ({ Connectors: (await import("./test/screenStubs")).stub("connectors") }));
vi.mock("./screens/Cost", async () => ({ default: (await import("./test/screenStubs")).stub("cost") }));
vi.mock("./screens/PullRequests", async () => ({ default: (await import("./test/screenStubs")).stub("prs") }));
vi.mock("./screens/Connect", async () => ({ default: (await import("./test/screenStubs")).stub("connect") }));
vi.mock("./screens/Settings", async () => ({ default: (await import("./test/screenStubs")).stub("settings") }));
vi.mock("./screens/CreateWorkspace", async () => ({ default: (await import("./test/screenStubs")).stub("create-workspace") }));
vi.mock("./screens/Lumi", async () => ({ default: (await import("./test/screenStubs")).LumiStub }));
vi.mock("./components/NewTaskDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-task") }));
vi.mock("./components/NewArtifactDialog", async () => ({ default: (await import("./test/screenStubs")).stub("new-artifact") }));
vi.mock("./components/WorkspaceMenu", () => ({
  default: function SwitchProbe({ onSwitch }: { onSwitch: (id: string) => void }) {
    return (
      <button type="button" onClick={() => onSwitch("w2")}>
        Switch to w2
      </button>
    );
  },
}));

import App from "./App";

const w1 = { id: "w1", name: "Acme", slug: "acme", defaultPrefix: "HUL", lumiHarness: null, lumiModel: null };
const w2 = { id: "w2", name: "Beta", slug: "beta", defaultPrefix: "BET", lumiHarness: null, lumiModel: null };
const skill = (id: string, description: string) => ({ id, name: id, description }) as unknown as Skill;
const doc = (source: string): WorkflowDoc => ({ source, updatedAt: null, sections: [], errors: [] });
const SKILLS: Record<string, Skill[]> = { w1: [skill("s1", "Acme's")], w2: [skill("s2", "Beta's")] };
const WORKFLOWS: Record<string, WorkflowDoc> = { w1: doc("acme workflow"), w2: doc("beta workflow") };

function primeApi() {
  api.connect.mockResolvedValue({ url: "http://localhost", token: "t" });
  api.loadWorkspace.mockImplementation(async (id?: string | null) => {
    const workspace = id === "w2" ? w2 : w1;
    return { workspaces: [w1, w2], workspace, projects: [], agents: [] };
  });
  api.loadWorkspaceIssues.mockResolvedValue([]);
  api.loadDoneIssueCount.mockResolvedValue(0);
  api.loadMilestones.mockResolvedValue([]);
  api.loadArtifacts.mockResolvedValue([]);
  api.loadWorkflow.mockImplementation(async (id: string) => WORKFLOWS[id]);
  api.loadSkills.mockImplementation(async (id: string) => SKILLS[id]);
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

async function openOnW1(view: "skills" | "workflow") {
  render(<App />);
  await screen.findByTestId("screen-tasks");
  menu(`go.${view}`);
  const probe = await screen.findByTestId(`screen-${view}`);
  await waitFor(() => expect(probe.dataset[view === "skills" ? "skills" : "source"]).not.toBe("none"));
}

async function switchToW2() {
  fireEvent.click(screen.getByTitle("Switch workspace"));
  fireEvent.click(screen.getByText("Switch to w2"));
  await screen.findByTestId("screen-tasks");
  await waitFor(() => expect(api.loadWorkspace).toHaveBeenCalledWith("w2"));
}

async function shownSkills() {
  menu("go.skills");
  const probe = await screen.findByTestId("screen-skills");
  await waitFor(() => expect(probe.dataset.skills).not.toBe("none"));
  return probe.dataset.skills;
}

beforeEach(() => {
  localStorage.clear();
  for (const mock of Object.values(api)) mock.mockReset();
  handed.onList.clear();
  handed.onSaved.clear();
  primeApi();
});

describe("a Skills hand-back from the previous workspace", () => {
  it("is dropped when it lands after the new workspace's refresh", async () => {
    await openOnW1("skills");
    await switchToW2();
    await waitFor(() => expect(api.loadSkills).toHaveBeenCalledWith("w2"));
    await act(() => new Promise((done) => setTimeout(done, 50)));
    // Later refreshes stay in flight, so what shows is what App kept.
    api.loadSkills.mockImplementation(() => new Promise(() => {}));
    await act(async () => handed.onList.get("w1")?.([skill("s1", "Acme's, edited")]));
    expect(await shownSkills()).toBe("s2");
  });

  it("does not keep the new workspace's refresh from landing its skills", async () => {
    await openOnW1("skills");
    let landW2: (list: Skill[]) => void = () => {};
    api.loadSkills.mockImplementation((id: string) =>
      id === "w2" ? new Promise<Skill[]>((done) => (landW2 = done)) : Promise.resolve(SKILLS[id]),
    );
    await switchToW2();
    await waitFor(() => expect(api.loadSkills).toHaveBeenCalledWith("w2"));
    await act(async () => handed.onList.get("w1")?.([skill("s1", "Acme's, edited")]));
    await act(async () => landW2(SKILLS.w2));
    expect(await shownSkills()).toBe("s2");
  });
});

describe("a Workflow save from the previous workspace", () => {
  it("neither replaces the new workspace's document nor loads the old workspace again", async () => {
    await openOnW1("workflow");
    await switchToW2();
    await waitFor(() => expect(api.loadWorkflow).toHaveBeenCalledWith("w2"));
    api.loadWorkflow.mockClear();
    await act(async () => handed.onSaved.get("w1")?.(doc("acme workflow, saved")));
    menu("go.workflow");
    const probe = await screen.findByTestId("screen-workflow");
    await waitFor(() => expect(probe.dataset.source).toBe("beta workflow"));
    expect(api.loadWorkflow).not.toHaveBeenCalledWith("w1");
  });

  it("is kept when it comes from the workspace on screen", async () => {
    await openOnW1("workflow");
    // The refresh a save starts stays in flight, so what shows is the hand-back.
    api.loadWorkflow.mockImplementation(() => new Promise(() => {}));
    await act(async () => handed.onSaved.get("w1")?.(doc("acme workflow, saved")));
    expect(api.loadWorkflow).toHaveBeenCalledWith("w1");
    await waitFor(() => expect(screen.getByTestId("screen-workflow").dataset.source).toBe("acme workflow, saved"));
  });
});
