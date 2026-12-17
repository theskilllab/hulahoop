import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Agent, Issue } from "../api";

const room = vi.hoisted(() => ({
  running: 4,
  waiting: 1,
  freeMemoryBytes: 1_100_000_000,
  freeDiskBytes: 0,
  freeCpuCores: 0,
  maxRuns: 4,
  paused: 0,
  reportedAt: "2026-01-01T00:00:00Z",
}));
vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  loadRunnerCapacity: vi.fn(async () => room),
}));

import { publishRunnerCapacity } from "../runnerCapacity";
import AgentBox from "./AgentBox";

const agents = [
  { id: "a1", name: "Developer" },
  { id: "a2", name: "Reviewer" },
] as unknown as Agent[];

const issue = (over: Record<string, unknown> = {}) =>
  ({
    id: "i1",
    key: "HUL-1",
    title: "A task",
    status: "todo",
    currentRun: null,
    nextAgent: { id: "a1", name: "Developer" },
    runLimit: 10,
    runsSinceCap: 0,
    ...over,
  }) as unknown as Issue;

const live = (status: "running" | "queued", over: Record<string, unknown> = {}) => ({
  id: "r1",
  agentId: "a2",
  status,
  waitReason: null,
  ...over,
});

function show(value: Issue, options: { busy?: boolean; onOpenLiveView?: (id: string) => void } = {}) {
  const busy = options.busy ?? false;
  const onOpenLiveView = "onOpenLiveView" in options ? options.onOpenLiveView : vi.fn();
  const onStart = vi.fn();
  const view = render(<AgentBox issue={value} agents={agents} busy={busy} onStart={onStart} onOpenLiveView={onOpenLiveView} />);
  return { ...view, onStart, onOpenLiveView };
}

const box = () => document.querySelector("section.agent-box") as HTMLElement | null;

afterEach(() => {
  cleanup();
  publishRunnerCapacity(null);
});

describe("AgentBox while a run is going", () => {
  it("names the run's agent, says it is working and opens its live view", async () => {
    const { onOpenLiveView } = show(issue({ status: "in_progress", currentRun: live("running") }));
    expect(screen.getByRole("region", { name: "Agent" })).toBe(box());
    const text = box()!.textContent ?? "";
    expect(box()!.querySelector("strong")?.textContent).toBe("Reviewer");
    expect(text).toContain("Working now");
    expect(text).toContain("Working on this now.");
    expect(screen.queryByRole("button", { name: /Start agent/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Open live view/ }));
    expect(onOpenLiveView).toHaveBeenCalledTimes(1);
    expect(onOpenLiveView).toHaveBeenCalledWith("a2");
  });

  it("follows the live run even on a task in To do", () => {
    show(issue({ currentRun: live("running") }));
    expect(screen.getByRole("button", { name: /Open live view/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Start agent/ })).toBeNull();
  });

  it("says Agent when the run's agent is not on the roster", () => {
    show(issue({ status: "in_progress", currentRun: live("running", { agentId: "gone" }) }));
    expect(box()!.querySelector("strong")?.textContent).toBe("Agent");
  });

  it("has no Open live view button when nobody can open one", () => {
    show(issue({ status: "in_progress", currentRun: live("running") }), { onOpenLiveView: undefined });
    expect(box()).not.toBeNull();
    expect(screen.queryByRole("button", { name: /Open live view/ })).toBeNull();
  });
});

describe("AgentBox while a run is queued", () => {
  it("says Queued with the fallback line when no runner reports a reason", () => {
    show(issue({ status: "in_progress", currentRun: live("queued") }));
    const text = box()!.textContent ?? "";
    expect(text).toContain("Reviewer");
    expect(text).toContain("Queued");
    expect(text).toContain("Queued. It starts when the runner has room.");
    expect(screen.getByRole("button", { name: /Open live view/ })).toBeTruthy();
  });

  it("says why the run waits when the runner reports it", () => {
    const reason = "Needs 3.1 GB more memory to start";
    act(() => publishRunnerCapacity(room));
    show(issue({ status: "in_progress", currentRun: live("queued", { waitReason: reason }) }));
    const text = box()!.textContent ?? "";
    expect(text).toContain(reason);
    expect(text).not.toContain("Queued. It starts when the runner has room.");
    expect(screen.getByRole("button", { name: /Open live view/ })).toBeTruthy();
  });

  it("carries the breakdown in the reason's tooltip when the runner reported it", () => {
    const reason = "Needs 3.1 GB more memory to start";
    const detail =
      "Needs about 4.5 GB. 1.4 GB is left after the 2.5 GB reserve and running builds; the host has 6.7 GB free.";
    act(() => publishRunnerCapacity(room));
    show(issue({ status: "in_progress", currentRun: live("queued", { waitReason: reason, waitDetail: detail }) }));
    const line = screen.getByText(reason);
    expect(box()!.contains(line)).toBe(true);
    expect(line.getAttribute("title")).toBe(detail);
  });

  it("has no tooltip on a reason that came without a breakdown", () => {
    const reason = "All 8 run slots are in use";
    act(() => publishRunnerCapacity(room));
    show(issue({ status: "in_progress", currentRun: live("queued", { waitReason: reason, waitDetail: null }) }));
    expect(screen.getByText(reason).hasAttribute("title")).toBe(false);
  });
});

// Done when 2: a running run that waits for build room says why, like a queued one.
describe("AgentBox while a run waits for build room", () => {
  const reason = "Needs 3.1 GB more memory to build";
  const detail = "Needs about 4.5 GB. 1.4 GB is left after the 2.5 GB reserve and running builds.";

  it("shows the reason, not that it is working, with the figures as its tooltip", () => {
    act(() => publishRunnerCapacity(room));
    show(issue({ status: "in_progress", currentRun: live("running", { waitingForRoom: true, waitReason: reason, waitDetail: detail }) }));
    const text = box()!.textContent ?? "";
    expect(text).not.toContain("Working on this now.");
    expect(text).not.toContain("Working now");
    expect(text).toContain("Waiting for room");
    const line = screen.getByText(reason);
    expect(box()!.contains(line)).toBe(true);
    expect(line.getAttribute("title")).toBe(detail);
    expect(screen.getByRole("button", { name: /Open live view/ })).toBeTruthy();
  });

  it("says it waits for build room when it has no reason yet", () => {
    act(() => publishRunnerCapacity(room));
    show(issue({ status: "in_progress", currentRun: live("running", { waitingForRoom: true }) }));
    const text = box()!.textContent ?? "";
    expect(text).toContain("Waiting for build room.");
    expect(text).not.toContain("Queued. It starts when the runner has room.");
    expect(text).not.toContain("Working on this now.");
  });

  it("says it waits for build room while no runner reports", () => {
    show(issue({ status: "in_progress", currentRun: live("running", { waitingForRoom: true, waitReason: reason }) }));
    expect(box()!.textContent).toContain("Waiting for build room.");
  });
});

describe("AgentBox with no live run", () => {
  it("offers to start the agent the workflow names next", async () => {
    const { onStart } = show(issue());
    const text = box()!.textContent ?? "";
    expect(text).toContain("Developer");
    expect(text).toContain("The workflow names Developer next.");
    expect(screen.queryByRole("button", { name: /Open live view/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Start agent/ }));
    expect(onStart).toHaveBeenCalledTimes(1);
  });

  it("names the next agent from the server even when it is not on the roster", () => {
    show(issue({ nextAgent: { id: "a9", name: "Architect" } }));
    expect(box()!.textContent).toContain("The workflow names Architect next.");
  });

  it("disables Start agent while an action is busy", () => {
    show(issue(), { busy: true });
    expect((screen.getByRole("button", { name: /Start agent/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("is not there when the workflow names nobody next", () => {
    show(issue({ nextAgent: null }));
    expect(box()).toBeNull();
    expect(screen.queryByRole("button", { name: /Start agent/ })).toBeNull();
  });

  it("is not there when the task has used its runs", () => {
    show(issue({ runLimit: 10, runsSinceCap: 10 }));
    expect(box()).toBeNull();
  });

  it("is not there outside To do", () => {
    for (const status of ["backlog", "in_progress", "blocked", "in_review", "done", "cancelled"]) {
      const { unmount } = show(issue({ status }));
      expect(box(), status).toBeNull();
      unmount();
    }
  });

  it("is not there for a finished run", () => {
    show(issue({ status: "in_progress", currentRun: live("running", { status: "succeeded" }) }));
    expect(box()).toBeNull();
  });
});
