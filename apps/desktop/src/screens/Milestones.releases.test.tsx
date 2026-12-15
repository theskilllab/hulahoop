import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Milestone, Project, Repo } from "../api";
import type { Release, ReleaseRow } from "../releaseApi";
import { requestRelease, takeRequest } from "../releaseOpen";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
  uploadArtifact: vi.fn(),
}));

const api = vi.hoisted(() => ({
  milestoneReleases: vi.fn(),
  issueRelease: vi.fn(),
  previewRelease: vi.fn(),
  release: vi.fn(),
  saveReleaseDraft: vi.fn(),
  deleteReleaseDraft: vi.fn(),
  writeReleaseNotes: vi.fn(),
  releaseCi: vi.fn(),
  publishRelease: vi.fn(),
  contentsWriteMissing: vi.fn(),
}));

vi.mock("../releaseApi", async (importOriginal) => ({ ...(await importOriginal<typeof import("../releaseApi")>()), ...api }));

import Milestones from "./Milestones";

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

const milestone = (over: Partial<Milestone>): Milestone => ({
  id: "m1",
  projectId: "p1",
  title: "Alpha",
  body: "",
  status: "open",
  targetDate: "2999-01-01",
  createdAt: "2026-01-01T00:00:00Z",
  ...over,
});

const repo = (id: string, name: string) => ({ id, name, baseBookmark: "main" }) as unknown as Repo;
const project = (id: string, repos: Repo[]): Project => ({ id, name: `Project ${id}`, prefix: "EX", color: "#2f7ad8", repos });

const row: ReleaseRow = {
  id: "r1",
  milestoneId: "c",
  repoId: "repo-a",
  repoName: "app",
  version: "v1.0.0",
  name: null,
  state: "draft",
  prerelease: false,
  taskCount: 2,
  date: "2026-03-01T12:00:00Z",
};

const none = { state: "none", written: false, reason: null, taskCount: 0 } as const;

const saved: Release = {
  ...row,
  target: "main",
  targetCommit: null,
  tasks: [],
  leftOut: [],
  notes: "Saved notes.",
  notesEdited: false,
  writing: none,
  url: null,
  publishError: null,
};

function setup(milestones: Milestone[], projects: Project[]) {
  return render(
    <Milestones
      onNewArtifact={() => {}}
      workspaceId="w1"
      projects={projects}
      milestones={milestones}
      issues={[]}
      artifacts={[]}
      onChanged={() => {}}
      onOpenIssue={() => {}}
      onOpenArtifacts={() => {}}
    />,
  );
}

const withRepo = [project("p1", [repo("repo-a", "app")]), project("p2", [repo("repo-b", "server")])];

beforeEach(() => {
  sessionStorage.clear();
  takeRequest();
  for (const fn of Object.values(api)) fn.mockReset();
  api.milestoneReleases.mockResolvedValue([]);
  api.previewRelease.mockResolvedValue({ version: "v0.1.0", target: "main", tasks: [], notes: "", writing: none });
  api.writeReleaseNotes.mockResolvedValue(none);
  api.release.mockResolvedValue(saved);
  api.contentsWriteMissing.mockResolvedValue(false);
  api.releaseCi.mockResolvedValue({ state: "passing", failedCheck: null, problem: null });
});

describe("Milestones, releases", () => {
  it("lists the selected milestone's releases", async () => {
    api.milestoneReleases.mockResolvedValue([{ ...row, milestoneId: "m1" }]);
    setup([milestone({})], withRepo);
    expect(await screen.findByText(/Releases · 1/)).toBeTruthy();
    expect(api.milestoneReleases).toHaveBeenCalledWith("m1");
    expect(screen.getByText("v1.0.0")).toBeTruthy();
  });

  it("shows the empty section and opens New release on the milestone's repository", async () => {
    setup([milestone({})], withRepo);
    expect(await screen.findByText("No releases yet")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "New release" }));
    expect(screen.getByRole("dialog", { name: "New release" })).toBeTruthy();
    await waitFor(() => expect(api.previewRelease).toHaveBeenCalledWith("repo-a", null, []));
    // Only the milestone's own project's repository is offered.
    expect(screen.queryByRole("button", { name: "Repository" })).toBeNull();
  });

  it("offers every project's repositories for a workspace milestone", async () => {
    setup([milestone({ projectId: null })], withRepo);
    await userEvent.click(await screen.findByRole("button", { name: "New release" }));
    await userEvent.click(screen.getByRole("button", { name: "Repository" }));
    expect(screen.getByRole("option", { name: "app" })).toBeTruthy();
    expect(screen.getByRole("option", { name: "server" })).toBeTruthy();
  });

  it("disables New release while the project has no repository", async () => {
    setup([milestone({})], [project("p1", [])]);
    const button = (await screen.findByRole("button", { name: "New release" })) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    expect(button.title).toBe("Link a repository to the project first");
  });

  it("opens a saved release from its row", async () => {
    api.milestoneReleases.mockResolvedValue([{ ...row, milestoneId: "m1" }]);
    const { container } = setup([milestone({})], withRepo);
    await screen.findByText(/Releases · 1/);
    const rows = [...container.querySelectorAll<HTMLElement>(".mt-row button.mt-main")];
    const releaseRow = rows.find((button) => button.textContent?.includes("v1.0.0")) as HTMLElement;
    await userEvent.click(releaseRow);
    expect(await screen.findByRole("dialog", { name: "Edit draft release" })).toBeTruthy();
    expect(api.release).toHaveBeenCalledWith("r1");
  });

  it("answers a request from a task: switches to All for a hidden milestone, selects it and opens the release", async () => {
    api.milestoneReleases.mockResolvedValue([row]);
    requestRelease({ milestoneId: "c", releaseId: "r1" });
    const { container } = setup([milestone({}), milestone({ id: "c", title: "Shipped", status: "closed" })], withRepo);
    expect(await screen.findByRole("dialog", { name: "Edit draft release" })).toBeTruthy();
    expect(api.release).toHaveBeenCalledWith("r1");
    const group = screen.getByRole("group", { name: "Which milestones to show" });
    expect(within(group).getByRole("button", { name: /^All/ }).getAttribute("aria-pressed")).toBe("true");
    expect(container.querySelector(".msdetail h2")?.textContent).toBe("Shipped");
    expect(takeRequest()).toBeNull();
  });

  it("shows Missing · Contents write when one of the milestone's repositories lacks it", async () => {
    api.contentsWriteMissing.mockImplementation(async (repoId: string) => repoId === "repo-b");
    setup([milestone({ projectId: null })], withRepo);
    expect(await screen.findByText("Missing · Contents write")).toBeTruthy();
    expect(api.contentsWriteMissing).toHaveBeenCalledWith("repo-a");
    expect(api.contentsWriteMissing).toHaveBeenCalledWith("repo-b");
  });

  it("shows no permission chip when every repository has it", async () => {
    setup([milestone({})], withRepo);
    await screen.findByText("No releases yet");
    await waitFor(() => expect(api.contentsWriteMissing).toHaveBeenCalledWith("repo-a"));
    expect(screen.queryByText("Missing · Contents write")).toBeNull();
  });

  it("closes the sheet and says so after publishing", async () => {
    api.milestoneReleases.mockResolvedValue([{ ...row, milestoneId: "m1", version: "v1.3.0" }]);
    const draft = { ...saved, milestoneId: "m1", version: "v1.3.0", targetCommit: "0123456789abcdef" };
    api.release.mockResolvedValue(draft);
    api.saveReleaseDraft.mockResolvedValue(draft);
    api.publishRelease.mockResolvedValue({ ...draft, state: "published" });
    const { container } = setup([milestone({})], withRepo);
    await screen.findByText(/Releases · 1/);
    await userEvent.click(container.querySelector(".mt-row button.mt-main") as HTMLElement);
    await screen.findByRole("dialog", { name: "Edit draft release" });
    await userEvent.click(await screen.findByRole("button", { name: "Publish to GitHub" }));
    await userEvent.click(await screen.findByRole("button", { name: "Publish" }));
    expect(await screen.findByText("Published v1.3.0 on GitHub")).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "Edit draft release" })).toBeNull();
  });
});
