import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { GithubRepo, IssueSummary, Project, Repo, Workspace } from "../api";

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

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import ProjectDialog from "./ProjectDialog";

// jsdom has <dialog> but not its modal methods.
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

const HISTORY = "This repository has run history, which unlinking would delete.";

const apiRepo: Repo = {
  id: "r1",
  name: "api",
  remoteUrl: "https://github.com/acme/api.git",
  vcs: "jj",
  baseBookmark: "main",
  contractVersion: "1",
  fetchedAt: null,
  description: "The billing API.",
  unlinkRefusal: null,
};

const webRepo: Repo = {
  id: "r2",
  name: "web",
  remoteUrl: "https://github.com/acme/web.git",
  vcs: "jj",
  baseBookmark: "main",
  contractVersion: "1",
  fetchedAt: null,
  description: null,
  unlinkRefusal: null,
};

const project: Project = {
  id: "p1",
  name: "Billing",
  prefix: "BIL",
  color: "#2f7ad8",
  repos: [apiRepo, webRepo],
};

/**
 * A repository with everything the server records about it, as an older
 * query would still return it: none of it belongs in the row.
 */
const recorded = {
  ...apiRepo,
  environment: "flake",
  setupCommand: "just setup",
  formatCommand: "just fmt",
  cacheVariables: "CARGO_HOME",
  onboardedAt: null,
  onboarding: { issueId: "i1", issueKey: "BIL-1", status: "in_progress" },
  recordings: [
    { field: "setup", setBy: "run", person: null, agent: "Developer", issueKey: "BIL-1", runId: "run-1", setAt: "2026-12-04T12:00:00Z" },
  ],
  toolFolders: [
    {
      id: "f1",
      path: "/opt/go",
      onPath: ["bin"],
      why: "the setup command runs go",
      state: "pending",
      askedBy: "Developer",
      issueKey: "BIL-1",
      decidedBy: null,
      createdAt: "2026-12-05T12:00:00Z",
      decidedAt: null,
    },
  ],
} as unknown as Repo;

const githubApi: GithubRepo = {
  fullName: "acme/api",
  name: "api",
  owner: "acme",
  private: false,
  archived: false,
  defaultBranch: "main",
  cloneUrl: apiRepo.remoteUrl!,
} as GithubRepo;

function setup(shown: Project | null = project) {
  const reload = vi.fn().mockResolvedValue(undefined);
  const notify = vi.fn();
  const onClose = vi.fn();
  render(
    <ProjectDialog
      workspace={workspace}
      project={shown}
      projects={shown ? [shown] : []}
      issues={[] as IssueSummary[]}
      reload={reload}
      notify={notify}
      onClose={onClose}
    />,
  );
  return { reload, notify, onClose };
}

/** Every `gql` call that sends a repository description. */
function descriptionCalls() {
  return api.gql.mock.calls.filter(
    ([query, variables]) =>
      String(query).includes("updateRepo") &&
      (String(query).includes("description") || (variables && "description" in (variables as object))),
  );
}

/** Every `gql` call that would change a repository on the server, by any route. */
function repoWrites() {
  const viaGql = api.gql.mock.calls.filter(([query]) => /unlinkRepo|addRepo|updateRepo|setRepo\w*Settings/.test(String(query)));
  return [...viaGql, ...api.unlinkRepo.mock.calls, ...api.addRepo.mock.calls, ...api.setBaseBookmark.mock.calls];
}

async function saveAndClose(onClose: ReturnType<typeof vi.fn>) {
  await userEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(onClose).toHaveBeenCalled());
}

beforeEach(() => {
  for (const mock of Object.values(api)) mock.mockReset();
  api.gql.mockResolvedValue({ updateRepo: { id: "r1" } });
  api.addRepo.mockResolvedValue("r-new");
  api.unlinkRepo.mockResolvedValue(undefined);
  api.setBaseBookmark.mockResolvedValue(undefined);
  api.updateProject.mockResolvedValue(undefined);
  api.setProjectPrefix.mockResolvedValue(undefined);
  api.fetchRepo.mockResolvedValue(undefined);
  api.loadGithubRepos.mockResolvedValue([githubApi]);
});

describe("ProjectDialog repository description", () => {
  it("shows the stored description in the repository's panel", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    const field = screen.getByLabelText("Description") as HTMLInputElement;
    expect(field.value).toBe("The billing API.");
    expect(field.maxLength).toBe(200);
  });

  it("starts an empty field for a repository with no description", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "web" }));
    expect((screen.getByLabelText("Description") as HTMLInputElement).value).toBe("");
  });

  it("saves an edited description with updateRepo", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    const field = screen.getByLabelText("Description");
    fireEvent.change(field, { target: { value: "Invoices and payments." } });
    await userEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());

    const calls = descriptionCalls();
    expect(calls).toHaveLength(1);
    const [query, variables] = calls[0];
    expect(String(query)).toContain("updateRepo");
    expect(variables).toMatchObject({ id: "r1", description: "Invoices and payments." });
  });

  it("sends no description when it was not touched", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    expect(screen.getByLabelText("Description")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(descriptionCalls()).toHaveLength(0);
  });
});

describe("ProjectDialog repository rows, as in v0.1.0 (Done when 1)", () => {
  const absent = [/Environment/i, /Setup/i, /Format/i, /Tool folders/i, /Cache variables/i, /onboard/i, /just setup/, /Recorded by/];

  function expectNoneOfTheBlock() {
    const list = screen.getByRole("list", { name: "Linked repositories" });
    for (const text of absent) expect(within(list).queryByText(text)).toBeNull();
    expect(screen.queryByLabelText(/Setup command/i)).toBeNull();
    expect(screen.queryByLabelText(/Format command/i)).toBeNull();
    expect(screen.queryByRole("button", { name: /approve/i })).toBeNull();
  }

  it("shows none of the recorded setup on a closed row", async () => {
    setup({ ...project, repos: [recorded] });
    await waitFor(() => expect(screen.getByRole("button", { name: "api" })).toBeTruthy());
    expectNoneOfTheBlock();
  });

  it("shows only the url, description, base bookmark and fetch on an open row", async () => {
    setup({ ...project, repos: [recorded] });
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    expect(screen.getByText(apiRepo.remoteUrl!)).toBeTruthy();
    expect(screen.getByLabelText("Description")).toBeTruthy();
    expect(screen.getByLabelText("Base bookmark")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Fetch base" })).toBeTruthy();
    expectNoneOfTheBlock();
  });

  it("asks the server for no environments", async () => {
    const { onClose } = setup({ ...project, repos: [recorded] });
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    await saveAndClose(onClose);
    expect(api.gql.mock.calls.filter(([query]) => /environments|setRepo\w*Settings/.test(String(query)))).toHaveLength(0);
  });

  it("still saves an edited base bookmark", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    fireEvent.change(screen.getByLabelText("Base bookmark"), { target: { value: "trunk" } });
    await saveAndClose(onClose);
    expect(api.setBaseBookmark).toHaveBeenCalledWith("r1", "trunk");
  });
});

describe("ProjectDialog unlink a repository the server refuses (Done when 6)", () => {
  const refused: Project = { ...project, repos: [{ ...apiRepo, unlinkRefusal: HISTORY }, webRepo] };

  it("disables the unlink icon with the server's reason", async () => {
    setup(refused);
    const button = await screen.findByRole("button", { name: `Cannot unlink api: ${HISTORY}` });
    expect(button.getAttribute("aria-disabled")).toBe("true");
    expect(button.getAttribute("title")).toBe(HISTORY);
  });

  it("keeps the row and unlinks nothing when the disabled icon is clicked", async () => {
    const { onClose } = setup(refused);
    await userEvent.click(await screen.findByRole("button", { name: `Cannot unlink api: ${HISTORY}` }));
    expect(screen.getByRole("button", { name: "api" })).toBeTruthy();
    expect(screen.queryByText("Unlinked when you save")).toBeNull();
    await saveAndClose(onClose);
    expect(api.unlinkRepo).not.toHaveBeenCalled();
  });

  it("leaves a repository without a reason unlinkable", () => {
    setup(refused);
    const button = screen.getByRole("button", { name: "Unlink web" });
    expect(button.getAttribute("aria-disabled")).not.toBe("true");
  });
});

describe("ProjectDialog unlink is safe to try (Done when 7)", () => {
  it("keeps an unlinked row, shown as removed with Undo, and counts one fewer", async () => {
    setup();
    expect(screen.getByText("2 linked")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    const list = screen.getByRole("list", { name: "Linked repositories" });
    expect(within(list).getByText("api")).toBeTruthy();
    expect(within(list).getByText("Unlinked when you save")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Undo unlinking api" })).toBeTruthy();
    expect(screen.getByText("1 linked")).toBeTruthy();
  });

  it("closes the open row it unlinks", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    expect(screen.getByLabelText("Base bookmark")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    expect(screen.queryByLabelText("Base bookmark")).toBeNull();
  });

  it("changes nothing on the server after Unlink, Undo and Save", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    await userEvent.click(screen.getByRole("button", { name: "Undo unlinking api" }));
    expect(screen.getByText("2 linked")).toBeTruthy();
    expect(screen.queryByText("Unlinked when you save")).toBeNull();
    await saveAndClose(onClose);
    expect(repoWrites()).toEqual([]);
  });

  it("unlinks exactly that repository on Save", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    await saveAndClose(onClose);
    expect(api.unlinkRepo.mock.calls).toEqual([["r1"]]);
    expect(api.addRepo).not.toHaveBeenCalled();
    expect(descriptionCalls()).toHaveLength(0);
  });

  it("removes a repository linked in this dialog at once", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: /Link a repository/ }));
    const local = await screen.findByLabelText("Add a local repository");
    fireEvent.change(local, { target: { value: "/srv/tools" } });
    await userEvent.click(screen.getByRole("button", { name: "Add" }));
    expect(screen.getByText("3 linked")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Unlink tools" }));
    expect(screen.queryByText("tools")).toBeNull();
    expect(screen.queryByText("Unlinked when you save")).toBeNull();
    expect(screen.getByText("2 linked")).toBeTruthy();
  });
});

describe("ProjectDialog picking an unlinked repository again (Done when 8)", () => {
  it("puts back the same one when it is picked from the results", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    await userEvent.click(screen.getByRole("button", { name: /Link a repository/ }));
    const results = await screen.findByText("acme/api");
    await userEvent.click(within(results.closest("li")!).getByRole("button", { name: "Link" }));
    expect(screen.queryByText("Unlinked when you save")).toBeNull();
    expect(screen.getByText("2 linked")).toBeTruthy();
    await saveAndClose(onClose);
    expect(api.unlinkRepo).not.toHaveBeenCalled();
    expect(api.addRepo).not.toHaveBeenCalled();
    expect(repoWrites()).toEqual([]);
  });

  it("puts back the same one when its url is added as a local repository", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    await userEvent.click(screen.getByRole("button", { name: /Link a repository/ }));
    const local = await screen.findByLabelText("Add a local repository");
    fireEvent.change(local, { target: { value: apiRepo.remoteUrl } });
    const add = screen.getByRole("button", { name: "Add" }) as HTMLButtonElement;
    expect(add.disabled).toBe(false);
    await userEvent.click(add);
    expect(screen.queryByText("Unlinked when you save")).toBeNull();
    await saveAndClose(onClose);
    expect(api.unlinkRepo).not.toHaveBeenCalled();
    expect(api.addRepo).not.toHaveBeenCalled();
  });

  it("keeps an edited base bookmark of the repository it puts back", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    fireEvent.change(screen.getByLabelText("Base bookmark"), { target: { value: "trunk" } });
    await userEvent.click(screen.getByRole("button", { name: "Unlink api" }));
    await userEvent.click(screen.getByRole("button", { name: "Undo unlinking api" }));
    await saveAndClose(onClose);
    expect(api.setBaseBookmark.mock.calls).toEqual([["r1", "trunk"]]);
    expect(api.unlinkRepo).not.toHaveBeenCalled();
  });
});
