import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, describe, expect, it, vi } from "vitest";
import type { Milestone } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn(),
  uploadArtifact: vi.fn(),
}));

import Milestones from "./Milestones";

// jsdom has <dialog> but not its modal methods.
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
  projectId: null,
  title: "Beta launch",
  body: "",
  status: "open",
  targetDate: null,
  createdAt: "2026-01-01T00:00:00Z",
  ...over,
});

function setup(milestones: Milestone[], extra: Record<string, unknown> = {}) {
  return render(
    <Milestones
      {...extra}
      onNewArtifact={() => {}}
      workspaceId="w1"
      projects={[]}
      milestones={milestones}
      issues={[]}
      artifacts={[]}
      onChanged={() => {}}
      onOpenIssue={() => {}}
      onOpenArtifacts={() => {}}
    />,
  );
}

describe("Milestones page", () => {
  it("opens New milestone as a dialog, not an inline panel", async () => {
    const { container } = setup([milestone({})]);
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "New milestone" }));
    expect(screen.getByRole("dialog", { name: "New milestone" })).toBeTruthy();
    expect(container.querySelector(".ms-new")).toBeNull();
    // The header button no longer turns into Cancel.
    expect(screen.getByRole("button", { name: "New milestone" })).toBeTruthy();
  });

  it("shows No due date once on a list row without a due date", () => {
    const { container } = setup([milestone({})]);
    const row = container.querySelector(".msrow") as HTMLElement;
    const meta = row.querySelector(".ms-meta") as HTMLElement;
    expect(meta.textContent?.match(/No due date/g)).toHaveLength(1);
    expect(meta.textContent).not.toMatch(/No date/);
    expect(within(row).getAllByText(/No due date/)).toHaveLength(1);
  });

  it("still shows the date and the countdown when a due date exists", () => {
    const { container } = setup([milestone({ targetDate: "2999-03-05" })]);
    const meta = container.querySelector(".msrow .ms-meta") as HTMLElement;
    expect(meta.textContent).toContain("Mar 5, 2999");
    expect(meta.textContent).toContain("left");
    expect(meta.textContent).not.toMatch(/No due date/);
  });

  it("opens New milestone once when the menu asks for it", () => {
    const onCreateHandled = vi.fn();
    const view = setup([milestone({})], { createRequested: true, onCreateHandled });
    expect(screen.getByRole("dialog", { name: "New milestone" })).toBeTruthy();
    expect(onCreateHandled).toHaveBeenCalledTimes(1);
    // App clears the request; the dialog stays open and is not asked for again.
    view.rerender(
      <Milestones
        createRequested={false}
        onCreateHandled={onCreateHandled}
        onNewArtifact={() => {}}
        workspaceId="w1"
        projects={[]}
        milestones={[milestone({})]}
        issues={[]}
        artifacts={[]}
        onChanged={() => {}}
        onOpenIssue={() => {}}
        onOpenArtifacts={() => {}}
      />,
    );
    expect(screen.getByRole("dialog", { name: "New milestone" })).toBeTruthy();
    expect(onCreateHandled).toHaveBeenCalledTimes(1);
  });

  it("does not open New milestone without a request", () => {
    const onCreateHandled = vi.fn();
    setup([milestone({})], { createRequested: false, onCreateHandled });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(onCreateHandled).not.toHaveBeenCalled();
  });
});

describe("Milestone detail description", () => {
  it("renders a markdown description as formatted text", async () => {
    const body = [
      "## Scope",
      "",
      "- Faster sync",
      "- Calmer **inbox** badges",
      "",
      "See [the notes](https://example.com/notes).",
    ].join("\n");
    const { container } = setup([milestone({ body })]);
    const view = await vi.waitFor(() => {
      const found = container.querySelector(".ms-body");
      expect(found?.querySelector("h2")).not.toBeNull();
      return found as HTMLElement;
    });
    expect(view.querySelector("h2")?.textContent).toBe("Scope");
    expect(view.querySelectorAll("ul > li")).toHaveLength(2);
    expect(view.querySelector("strong")?.textContent).toBe("inbox");
    const link = view.querySelector('a[target="_blank"]');
    expect(link?.getAttribute("href")).toBe("https://example.com/notes");
    expect(view.textContent).not.toContain("##");
    expect(view.textContent).not.toContain("**");
  });
});
