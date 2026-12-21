/**
 * Milestones at 820 on a tablet (iPad piece 3, D1, D2, D6, T2, T6): the
 * selected milestone shows beside the list in a pane titled Milestone; its
 * close button removes the detail and sets `nodetail`, with no row marked;
 * picking a row brings it back; a closed pane stays closed after leaving the
 * screen. Releases are listed read-only: no New release, no way into the
 * sheet, and a release asked for by a task only selects its milestone.
 */
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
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

import { atTablet, leaveTablet } from "../test/tablet";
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
const projects: Project[] = [{ id: "p1", name: "Project p1", prefix: "EX", color: "#2f7ad8", repos: [repo("repo-a", "app")] }];

const row: ReleaseRow = {
  id: "r1",
  milestoneId: "m1",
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

const alpha = milestone({});
const beta = milestone({ id: "m2", title: "Beta" });

function setup(milestones: Milestone[] = [alpha, beta]) {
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

const rows = () => [...document.querySelectorAll<HTMLElement>(".msrow")];
const rowFor = (title: string) => rows().find((entry) => entry.textContent?.includes(title)) as HTMLElement;
const marked = () => rows().filter((entry) => entry.getAttribute("aria-current") === "true");
const split = () => document.querySelector(".msplit") as HTMLElement;
const detail = () => document.querySelector<HTMLElement>(".msdetail");
const heading = () => document.querySelector(".msdetail h2")?.textContent;
const closeButton = () => screen.queryByRole("button", { name: "Close Milestones detail" });

beforeEach(async () => {
  sessionStorage.clear();
  takeRequest();
  for (const fn of Object.values(api)) fn.mockReset();
  api.milestoneReleases.mockResolvedValue([]);
  api.previewRelease.mockResolvedValue({ version: "v0.1.0", target: "main", tasks: [], notes: "", writing: none });
  api.contentsWriteMissing.mockResolvedValue(false);
  api.writeReleaseNotes.mockResolvedValue(none);
  api.release.mockResolvedValue(saved);
  api.releaseCi.mockResolvedValue({ state: "passing", failedCheck: null, problem: null });
  await atTablet();
});
afterEach(() => {
  takeRequest();
  leaveTablet();
});

describe("Milestones on a tablet", () => {
  it("shows the first milestone beside the list, in a pane titled Milestone with a close button", async () => {
    setup();
    const pane = document.querySelector(".detail-pane") as HTMLElement;
    expect(pane).toBeTruthy();
    expect(pane.querySelector(".detail-pane-title")?.textContent).toBe("Milestone");
    expect(within(pane).getByRole("button", { name: "Close Milestones detail" })).toBeTruthy();
    expect(pane.querySelector(".msdetail")).toBeTruthy();
    expect(heading()).toBe("Alpha");
    expect(split().classList.contains("nodetail")).toBe(false);
    expect(marked().map((entry) => entry.textContent?.includes("Alpha"))).toEqual([true]);
    await screen.findByText("No releases yet");
  });

  it("removes the detail on close, sets nodetail and marks no row", async () => {
    setup();
    await userEvent.click(closeButton()!);
    expect(detail()).toBeNull();
    expect(document.querySelector(".detail-pane")).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(rows()).toHaveLength(2);
    expect(marked()).toHaveLength(0);
  });

  it("brings the detail back with the picked row", async () => {
    setup();
    await userEvent.click(closeButton()!);
    await userEvent.click(rowFor("Beta"));
    expect(split().classList.contains("nodetail")).toBe(false);
    expect(heading()).toBe("Beta");
    expect(closeButton()).toBeTruthy();
    expect(marked().map((entry) => entry.textContent?.includes("Beta"))).toEqual([true]);
  });

  it("is still closed after leaving the screen and coming back", async () => {
    const first = setup();
    await userEvent.click(closeButton()!);
    first.unmount();
    setup();
    expect(rows()).toHaveLength(2);
    expect(detail()).toBeNull();
    expect(split().classList.contains("nodetail")).toBe(true);
    expect(marked()).toHaveLength(0);
  });
});

describe("Milestones' releases on a tablet", () => {
  it("lists a release with no New release button and no way into the sheet", async () => {
    api.milestoneReleases.mockResolvedValue([row]);
    setup([alpha]);
    expect(await screen.findByText(/Releases · 1/)).toBeTruthy();
    const version = screen.getByText("v1.0.0");
    expect(screen.queryByRole("button", { name: "New release" })).toBeNull();
    expect(version.closest("button")).toBeNull();
    expect(document.querySelector(".mt-row button")).toBeNull();
    await userEvent.click(version);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.release).not.toHaveBeenCalled();
    expect(api.previewRelease).not.toHaveBeenCalled();
  });

  it("answers a waiting request from a task by selecting its milestone in an open pane, with no sheet", async () => {
    api.milestoneReleases.mockResolvedValue([{ ...row, milestoneId: "m2" }]);
    const first = setup();
    await userEvent.click(closeButton()!);
    first.unmount();
    requestRelease({ milestoneId: "m2", releaseId: "r1" });
    setup();
    await waitFor(() => expect(heading()).toBe("Beta"));
    expect(split().classList.contains("nodetail")).toBe(false);
    expect(closeButton()).toBeTruthy();
    expect(await screen.findByText("v1.0.0")).toBeTruthy();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(api.release).not.toHaveBeenCalled();
    expect(takeRequest()).toBeNull();
  });
});
