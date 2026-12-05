import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, Project, Workspace } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn() }));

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
};

/** What a run of Developer in BIL-1 recorded for one field. */
function byRun(field: string) {
  return {
    field,
    setBy: "run",
    person: null,
    agent: "Developer",
    issueKey: "BIL-1",
    runId: "run-1",
    setAt: "2026-12-04T12:00:00Z",
  };
}

const project: Project = {
  id: "p1",
  name: "Billing",
  prefix: "BIL",
  color: "#2f7ad8",
  repos: [
    {
      id: "r1",
      name: "api",
      remoteUrl: "https://github.com/acme/api.git",
      vcs: "jj",
      baseBookmark: "main",
      contractVersion: "1",
      fetchedAt: null,
      description: "The billing API.",
      environment: "flake",
      setupCommand: "just setup",
      formatCommand: "just fmt",
      recordings: [byRun("environment"), byRun("setup"), byRun("format")],
    },
    {
      id: "r2",
      name: "web",
      remoteUrl: "https://github.com/acme/web.git",
      vcs: "jj",
      baseBookmark: "main",
      contractVersion: "1",
      fetchedAt: null,
      description: null,
      environment: null,
      setupCommand: "",
      formatCommand: "",
      recordings: [],
    },
  ],
};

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

/** Every `gql` call that saves a repository's environment or commands. */
function settingsCalls() {
  return api.gql.mock.calls.filter(([query]) => String(query).includes("setRepoSettings"));
}

beforeEach(() => {
  api.gql.mockReset();
  api.gql.mockImplementation(async (query: string) => {
    if (query.includes("environments")) {
      return {
        environments: [
          { name: "flake", label: "nix flake" },
          { name: "host", label: "host tools" },
        ],
      };
    }
    if (query.includes("setRepoSettings")) return { setRepoSettings: { id: "r1" } };
    return { updateRepo: { id: "r1" } };
  });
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

describe("ProjectDialog repository environment and commands", () => {
  it("shows what was recorded under a saved repository's name", async () => {
    setup();
    expect(await screen.findByText("nix flake")).toBeTruthy();
    expect(screen.getByText("just setup")).toBeTruthy();
    expect(screen.getByText("just fmt")).toBeTruthy();
    expect(screen.getAllByText(/Recorded by Developer in BIL-1/).length).toBeGreaterThan(0);
  });

  it("saves an edited setup command alone with setRepoSettings", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    const field = (await screen.findByLabelText("Setup command")) as HTMLTextAreaElement;
    expect(field.value).toBe("just setup");
    fireEvent.change(field, { target: { value: "npm ci\nnpm run build" } });
    await userEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());

    const calls = settingsCalls();
    expect(calls).toHaveLength(1);
    const variables = calls[0][1] as Record<string, unknown>;
    expect(variables).toMatchObject({ id: "r1", setupCommand: "npm ci\nnpm run build" });
    expect(variables).not.toHaveProperty("formatCommand");
    expect(variables).not.toHaveProperty("environment");
  });

  it("sends no settings when none was touched", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "api" }));
    await screen.findByLabelText("Setup command");
    await userEvent.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(settingsCalls()).toHaveLength(0);
  });

  it("shows nothing of it for a project with no repository", async () => {
    setup({ ...project, repos: [] });
    await waitFor(() => expect(screen.getByRole("button", { name: "Save changes" })).toBeTruthy());
    expect(screen.queryByText(/Not recorded yet/)).toBeNull();
    expect(screen.queryByText("Environment")).toBeNull();
    expect(screen.queryByLabelText("Setup command")).toBeNull();
  });

  it("shows nothing of it in a new project", async () => {
    setup(null);
    await waitFor(() => expect(screen.getByLabelText("Linked repositories")).toBeTruthy());
    expect(screen.queryByText(/Not recorded yet/)).toBeNull();
    expect(screen.queryByText("Environment")).toBeNull();
    expect(screen.queryByLabelText("Setup command")).toBeNull();
  });
});
