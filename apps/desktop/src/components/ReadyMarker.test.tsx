import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

// Contract (task "Unplanned or Ready in the app"): the task panel of a Backlog
// task shows the segmented control "Unplanned | Ready"; choosing the other
// option calls setIssueReady with it, then reloads. Any other status shows nothing.

const { setIssueReady } = vi.hoisted(() => ({
  setIssueReady: vi.fn(async (issueId: string, ready: boolean) => ({ id: issueId, ready })),
}));
vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  setIssueReady,
}));

import ReadyMarker from "./ReadyMarker";

afterEach(() => {
  cleanup();
  setIssueReady.mockReset();
  setIssueReady.mockImplementation(async (issueId: string, ready: boolean) => ({ id: issueId, ready }));
});

const task = (status: string, ready: boolean) => ({ id: "t1", status, ready }) as never;

function setup(status: string, ready: boolean) {
  const onChanged = vi.fn(async () => {});
  const onError = vi.fn();
  const view = render(<ReadyMarker issue={task(status, ready)} onChanged={onChanged} onError={onError} />);
  return { ...view, onChanged, onError };
}

const option = (name: string) => screen.getByRole("button", { name });
const pressed = (name: string) => option(name).getAttribute("aria-pressed");

describe("ReadyMarker", () => {
  it("shows an Unplanned Backlog task with Unplanned pressed", () => {
    setup("backlog", false);
    expect(screen.getByRole("group", { name: "Planning" })).toBeTruthy();
    expect(pressed("Unplanned")).toBe("true");
    expect(pressed("Ready")).toBe("false");
  });

  it("shows a Ready Backlog task with Ready pressed", () => {
    setup("backlog", true);
    expect(pressed("Ready")).toBe("true");
    expect(pressed("Unplanned")).toBe("false");
  });

  it("reads a task without the field as Unplanned", () => {
    render(<ReadyMarker issue={{ id: "t1", status: "backlog" } as never} onChanged={vi.fn()} onError={vi.fn()} />);
    expect(pressed("Unplanned")).toBe("true");
  });

  it("marks an Unplanned task Ready, then reloads", async () => {
    const { onChanged, onError } = setup("backlog", false);
    await userEvent.click(option("Ready"));
    expect(setIssueReady).toHaveBeenCalledTimes(1);
    expect(setIssueReady).toHaveBeenCalledWith("t1", true);
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(setIssueReady.mock.invocationCallOrder[0]).toBeLessThan(onChanged.mock.invocationCallOrder[0]);
    expect(onError).not.toHaveBeenCalled();
  });

  it("marks a Ready task Unplanned", async () => {
    const { onChanged } = setup("backlog", true);
    await userEvent.click(option("Unplanned"));
    expect(setIssueReady).toHaveBeenCalledTimes(1);
    expect(setIssueReady).toHaveBeenCalledWith("t1", false);
    expect(onChanged).toHaveBeenCalledTimes(1);
  });

  it("does nothing when the pressed option is clicked", async () => {
    const { onChanged } = setup("backlog", true);
    await userEvent.click(option("Ready"));
    expect(setIssueReady).not.toHaveBeenCalled();
    expect(onChanged).not.toHaveBeenCalled();
  });

  it("shows the chosen state while saving and ignores further clicks", async () => {
    let finish: (value: { id: string; ready: boolean }) => void = () => {};
    setIssueReady.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
    setup("backlog", false);
    await userEvent.click(option("Ready"));
    expect(pressed("Ready")).toBe("true");
    await userEvent.click(option("Unplanned"));
    expect(setIssueReady).toHaveBeenCalledTimes(1);
    await act(async () => finish({ id: "t1", ready: true }));
  });

  it("reports a refused save and shows the task's state again", async () => {
    setIssueReady.mockImplementation(async () => {
      throw new Error("only a task in Backlog can be marked");
    });
    const { onChanged, onError } = setup("backlog", false);
    await userEvent.click(option("Ready"));
    expect(onError).toHaveBeenCalledWith("only a task in Backlog can be marked");
    expect(onChanged).not.toHaveBeenCalled();
    expect(pressed("Unplanned")).toBe("true");
    expect(pressed("Ready")).toBe("false");
  });

  for (const status of ["todo", "in_progress", "in_review", "blocked", "done", "cancelled"]) {
    it(`renders nothing for a task in ${status}`, () => {
      const { container } = setup(status, true);
      expect(container.innerHTML).toBe("");
    });
  }
});
