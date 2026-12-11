import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, RunnerCapacity } from "../api";

const { room, loadRunnerCapacity } = vi.hoisted(() => {
  const room = {
    running: 3,
    waiting: 1,
    freeMemoryBytes: 4_200_000_000,
    freeDiskBytes: 0,
    freeCpuCores: 0,
    maxRuns: 4,
    paused: 0,
    reportedAt: "2026-01-01T00:00:00Z",
  };
  return { room, loadRunnerCapacity: vi.fn(async (): Promise<typeof room | null> => room) };
});
vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  loadRunnerCapacity,
}));

import { publishRunnerCapacity } from "../runnerCapacity";
import { capacityLine } from "../screens/Tasks";
import { RunDot } from "./TaskBits";
import { TaskMeta } from "./TaskCard";

afterEach(() => {
  cleanup();
  loadRunnerCapacity.mockImplementation(async () => room);
});

const capacity: RunnerCapacity = room;

const issue = (currentRun: IssueSummary["currentRun"]): IssueSummary =>
  ({ id: "i1", key: "KEP-1", title: "Task", status: "in_progress", priority: "medium", currentRun }) as IssueSummary;

describe("RunDot", () => {
  const reason = "Waiting for CPU: needs ~1.0 cores, 0.4 free";

  it("marks a queued run with a still dot that says why on hover", () => {
    render(<RunDot run={{ status: "queued", waitReason: reason }} runnerOnline />);
    const dot = screen.getByLabelText("Agent queued");
    expect(dot.className).toBe("queued-dot");
    expect(dot.getAttribute("title")).toBe(reason);
  });

  it("only says queued once no runner keeps the reason fresh", () => {
    render(<RunDot run={{ status: "queued", waitReason: reason }} runnerOnline={false} />);
    expect(screen.getByLabelText("Agent queued").getAttribute("title")).toBe("Queued");
  });

  it("pulses for a run that is going, whatever reason it once had", () => {
    render(<RunDot run={{ status: "running", waitReason: "Waiting for disk" }} runnerOnline />);
    const dot = screen.getByLabelText("Agent working");
    expect(dot.className).toBe("pulse running-dot");
    expect(screen.queryByLabelText("Agent queued")).toBeNull();
  });

  it("shows nothing for a task with no live run", () => {
    const { container } = render(<RunDot run={{ status: "succeeded" }} runnerOnline />);
    expect(container.innerHTML).toBe("");
  });
});

describe("TaskMeta", () => {
  it("keeps the reason a run is queued off the card", async () => {
    const reason = "Waiting for CPU: needs ~1.0 cores, 0.4 free";
    await act(async () => {
      publishRunnerCapacity(capacity);
    });
    render(<TaskMeta issue={issue({ id: "r1", agentId: "a1", status: "queued", waitReason: reason })} />);
    expect(screen.getByLabelText("Agent queued")).toBeTruthy();
    expect(screen.queryByText(reason)).toBeNull();
  });
});

// HUL: work split across repositories. A task whose sibling must merge first
// says so on its card; the one that goes first names what waits for it.
describe("TaskMeta merge order", () => {
  const split = (over: Partial<IssueSummary>): IssueSummary =>
    ({ ...issue(null), mergeAfter: [], mergeBefore: [], ...over }) as IssueSummary;
  const order = () => document.querySelector(".task-order");

  it("says which task merges first", () => {
    render(<TaskMeta issue={split({ mergeAfter: ["HUL-14"] } as never)} />);
    const span = order();
    expect(span, "a .task-order span").not.toBeNull();
    expect(span!.textContent).toContain("after HUL-14");
    expect(span!.getAttribute("title")).toBe("Merge HUL-14 first");
  });

  it("says which task waits for this one when nothing comes before it", () => {
    render(<TaskMeta issue={split({ mergeBefore: ["HUL-13"] } as never)} />);
    const span = order();
    expect(span, "a .task-order span").not.toBeNull();
    expect(span!.textContent).toContain("before HUL-13");
    expect(span!.getAttribute("title")).toBe("Merge this before HUL-13");
  });

  it("names what must merge first over what waits, and joins several keys", () => {
    render(<TaskMeta issue={split({ mergeAfter: ["HUL-14", "HUL-15"], mergeBefore: ["HUL-13"] } as never)} />);
    expect(order()!.textContent).toContain("after HUL-14, HUL-15");
    expect(order()!.textContent).not.toContain("before");
  });

  it("shows neither for a task with nothing to wait on", () => {
    render(<TaskMeta issue={split({})} />);
    expect(order()).toBeNull();
    expect(screen.queryByText(/after HUL-|before HUL-/)).toBeNull();
  });
});

describe("capacityLine", () => {
  it("counts the runs going out of the runner's cap, and nothing else while none waits", () => {
    expect(capacityLine({ ...capacity, waiting: 0 })).toBe("3 of 4 running");
    expect(capacityLine({ ...capacity, waiting: 0, maxRuns: null })).toBe("3 running");
  });

  it("says how much more memory the next queued run needs", () => {
    expect(capacityLine({ ...capacity, shortBytes: 3_100_000_000, shortOf: "memory" })).toBe(
      "3 of 4 running · 1 queued · 3.1 GB short",
    );
  });

  it("names the disk when that is what is short", () => {
    expect(capacityLine({ ...capacity, shortBytes: 1_200_000_000, shortOf: "disk" })).toBe(
      "3 of 4 running · 1 queued · 1.2 GB disk short",
    );
  });

  it("only counts the queue when it waits for something other than room", () => {
    expect(capacityLine({ ...capacity, running: 4, waiting: 2 })).toBe("4 of 4 running · 2 queued");
    expect(capacityLine({ ...capacity, waiting: 0, shortBytes: 3_100_000_000 })).toBe("3 of 4 running");
  });

  it("says when a run is paused because the host is short of memory", () => {
    expect(capacityLine({ ...capacity, paused: 1 })).toBe("3 of 4 running · 1 queued · 1 paused for memory");
  });
});

describe("TaskMeta priority", () => {
  const prio = () => screen.getByRole("img", { name: /^Priority:/ }).getAttribute("aria-label");

  it("shows a sub-task its parent's priority, not its own", () => {
    render(<TaskMeta issue={{ ...issue(null), priority: "high", parent: { id: "p", key: "KEP-9", priority: "low" } }} />);
    expect(prio()).toBe("Priority: Low");
  });

  it("shows a task with no parent its own priority", () => {
    render(<TaskMeta issue={{ ...issue(null), priority: "high", parent: null }} />);
    expect(prio()).toBe("Priority: High");
  });
});

// The Ready marker lives in the task panel only: a card says nothing about it.
describe("TaskMeta planning marker", () => {
  it("shows no Ready or Unplanned on a Backlog card", () => {
    const backlog = { ...issue(null), status: "backlog", ready: true } as IssueSummary;
    const { container } = render(<TaskMeta issue={backlog} />);
    expect(container.textContent).not.toMatch(/Ready|Unplanned/);
    expect(screen.queryByRole("group", { name: "Planning" })).toBeNull();
  });
});
