import { render, screen } from "@testing-library/react";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Workspace } from "../api";

const api = vi.hoisted(() => ({ gql: vi.fn() }));

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), ...api }));

import { Projects } from "./Misc";

// jsdom has <dialog> but not its modal methods.
beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

beforeEach(() => {
  api.gql.mockResolvedValue({});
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

function projects(extra: Record<string, unknown>) {
  return (
    <Projects
      {...extra}
      projects={[]}
      issues={[]}
      milestones={[]}
      workspace={workspace}
      onChanged={async () => {}}
      onOpenTasks={() => {}}
    />
  );
}

describe("Projects page, asked to create from the menu", () => {
  it("opens New project once and reports the request handled", () => {
    const onCreateHandled = vi.fn();
    const view = render(projects({ createRequested: true, onCreateHandled }));
    expect(screen.getByRole("dialog", { name: "New project" })).toBeTruthy();
    expect(onCreateHandled).toHaveBeenCalledTimes(1);
    view.rerender(projects({ createRequested: false, onCreateHandled }));
    expect(screen.getByRole("dialog", { name: "New project" })).toBeTruthy();
    expect(onCreateHandled).toHaveBeenCalledTimes(1);
  });

  it("opens nothing without a request", () => {
    const onCreateHandled = vi.fn();
    render(projects({ createRequested: false, onCreateHandled }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(onCreateHandled).not.toHaveBeenCalled();
  });
});
