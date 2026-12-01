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
    },
  ],
};

function setup() {
  const reload = vi.fn().mockResolvedValue(undefined);
  const notify = vi.fn();
  const onClose = vi.fn();
  render(
    <ProjectDialog
      workspace={workspace}
      project={project}
      projects={[project]}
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

beforeEach(() => {
  api.gql.mockReset();
  api.gql.mockResolvedValue({ updateRepo: { id: "r1" } });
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
