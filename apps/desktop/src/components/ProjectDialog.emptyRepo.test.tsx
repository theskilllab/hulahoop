import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { GithubRepo, IssueSummary, Project, Repo, Workspace } from "../api";

// Contract (plan: an empty linked repository gets its base branch, T4): the
// link dialog says when a GitHub repository is empty and which base Hulahoop
// will create, and a saved repository's row shows why its last fetch failed.

const api = vi.hoisted(() => ({
  gql: vi.fn(),
  addRepo: vi.fn(),
  unlinkRepo: vi.fn(),
  setBaseBookmark: vi.fn(),
  updateProject: vi.fn(),
  setProjectPrefix: vi.fn(),
  loadGithubRepos: vi.fn(),
  fetchRepo: vi.fn(),
}));
const repoState = vi.hoisted(() => ({ githubRepoEmpty: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));
vi.mock("../repoState", () => repoState);

import ProjectDialog from "./ProjectDialog";

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

const workspace: Workspace = {
  id: "w1",
  name: "Acme",
  slug: "acme",
  defaultPrefix: "HUL",
  lumiHarness: null,
  lumiModel: null,
  timeZone: null,
};

const saved = (overrides: Record<string, unknown>): Repo =>
  ({
    id: "r1",
    name: "api",
    remoteUrl: "https://github.com/acme/api.git",
    vcs: "jj",
    baseBookmark: "main",
    contractVersion: "1",
    fetchedAt: null,
    description: "The billing API.",
    unlinkRefusal: null,
    baseEmpty: false,
    fullName: "acme/api",
    fetchProblem: null,
    ...overrides,
  }) as unknown as Repo;

const project = (repos: Repo[]): Project => ({ id: "p1", name: "Billing", prefix: "BIL", color: "#2f7ad8", repos });

const site: GithubRepo = {
  fullName: "theskilllab/hulahoop-web",
  name: "hulahoop-web",
  owner: "theskilllab",
  private: false,
  archived: false,
  defaultBranch: "main",
  cloneUrl: "https://github.com/theskilllab/hulahoop-web.git",
} as GithubRepo;

function setup(shown: Project) {
  render(
    <ProjectDialog
      workspace={workspace}
      project={shown}
      projects={[shown]}
      issues={[] as IssueSummary[]}
      reload={vi.fn().mockResolvedValue(undefined)}
      notify={vi.fn()}
      onClose={vi.fn()}
    />,
  );
}

/** The dialog's text with backticks and runs of whitespace taken out. */
const shownText = () => (document.body.textContent ?? "").replace(/`/g, "").replace(/\s+/g, " ");

const EMPTY_LINE = (base: string) => `This repository is empty. Hulahoop will create ${base}.`;

async function linkSite() {
  await userEvent.click(screen.getByRole("button", { name: /Link a repository/ }));
  const result = await screen.findByText(site.fullName);
  await userEvent.click(within(result.closest("li")!).getByRole("button", { name: "Link" }));
}

beforeEach(() => {
  vi.clearAllMocks();
  api.gql.mockResolvedValue({});
  api.loadGithubRepos.mockResolvedValue([site]);
});

describe("an empty repository in the link dialog", () => {
  it("says the base will be created when GitHub has no commits", async () => {
    repoState.githubRepoEmpty.mockResolvedValue(true);
    setup(project([]));
    await linkSite();
    expect(repoState.githubRepoEmpty).toHaveBeenCalledWith("theskilllab/hulahoop-web");
    await waitFor(() => expect(shownText()).toContain(EMPTY_LINE("main")));
  });

  it("names the base as it is edited", async () => {
    repoState.githubRepoEmpty.mockResolvedValue(true);
    setup(project([]));
    await linkSite();
    await waitFor(() => expect(shownText()).toContain(EMPTY_LINE("main")));
    await userEvent.click(screen.getByRole("button", { name: "hulahoop-web" }));
    const base = screen.getByLabelText("Base bookmark");
    await userEvent.clear(base);
    await userEvent.type(base, "trunk");
    expect(shownText()).toContain(EMPTY_LINE("trunk"));
  });

  it("says nothing for a repository with commits", async () => {
    repoState.githubRepoEmpty.mockResolvedValue(false);
    setup(project([]));
    await linkSite();
    await waitFor(() => expect(repoState.githubRepoEmpty).toHaveBeenCalled());
    expect(shownText()).not.toContain("This repository is empty");
  });

  it("links the repository at once and says nothing when the check fails", async () => {
    repoState.githubRepoEmpty.mockRejectedValue(new Error("GitHub said no"));
    setup(project([]));
    await linkSite();
    expect(screen.getByRole("button", { name: "hulahoop-web" })).toBeTruthy();
    await waitFor(() => expect(repoState.githubRepoEmpty).toHaveBeenCalled());
    expect(shownText()).not.toContain("This repository is empty");
    expect(shownText()).not.toContain("GitHub said no");
  });

  it("never asks about a local path", async () => {
    repoState.githubRepoEmpty.mockResolvedValue(true);
    setup(project([]));
    await userEvent.click(screen.getByRole("button", { name: /Link a repository/ }));
    await userEvent.type(screen.getByLabelText("Add a local repository"), "/srv/site");
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(screen.getByRole("button", { name: "site" })).toBeTruthy();
    expect(repoState.githubRepoEmpty).not.toHaveBeenCalled();
  });
});

describe("a saved repository's row", () => {
  it("shows why its last fetch failed", () => {
    const reason = "This repository is empty and `main` could not be created: protected branch hook declined";
    setup(project([saved({ fetchProblem: reason })]));
    expect(shownText()).toContain(reason.replace(/`/g, ""));
  });

  it("shows nothing when its last fetch succeeded", () => {
    setup(project([saved({})]));
    expect(shownText()).not.toContain("could not be created");
  });
});
