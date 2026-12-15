import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { IssueSummary, SubTaskSummary } from "../api";
import SubTaskBlocked from "./SubTaskBlocked";
import { TaskMeta } from "./TaskCard";

// Contract (plan "A parent's status follows its sub-tasks", Done when 2, and
// plan "A blocked parent says which sub-tasks it waits on", D5): a parent with
// a blocked sub-task carries a red chip naming the blocked sub-tasks, at most
// two keys and then +N, every key in its title, whatever its own status. A
// parent with no blocked sub-task has none. The chip is drawn in the task
// panel, beside the Sub-tasks heading; on the card, the marker names the
// blocked sub-task instead (plan "a fixed-width sub-task marker", D7).

afterEach(cleanup);

const sub = (key: string, status: string): SubTaskSummary =>
  ({ id: `id-${key}`, key, title: `Title ${key}`, status, assignee: null, currentRun: null }) as SubTaskSummary;

const parent = (status: string, subTasks: SubTaskSummary[]): IssueSummary =>
  ({ id: "p", key: "HUL-44", title: "Parent", status, priority: "medium", subTasks }) as unknown as IssueSummary;

const chip = () => document.querySelector<HTMLElement>(".sub-blocked");

describe("SubTaskBlocked", () => {
  it("names the blocked sub-task of a parent in progress", () => {
    render(<SubTaskBlocked issue={parent("in_progress", [sub("HUL-45", "in_progress"), sub("HUL-46", "blocked")])} />);
    const marker = chip();
    expect(marker).not.toBeNull();
    expect(marker!.classList.contains("chip")).toBe(true);
    expect(marker!.classList.contains("bad")).toBe(true);
    expect(marker!.textContent).toBe("Blocked: HUL-46");
    expect(marker!.title).toContain("HUL-46");
  });

  it("shows at most two keys, then +N, and every key in its title", () => {
    const subs = [sub("HUL-45", "blocked"), sub("HUL-46", "blocked"), sub("HUL-47", "blocked"), sub("HUL-48", "in_progress")];
    render(<SubTaskBlocked issue={parent("in_progress", subs)} />);
    const marker = chip()!;
    expect(marker.textContent).toContain("Blocked: HUL-45, HUL-46");
    expect(marker.textContent).toContain("+1");
    expect(marker.textContent).not.toContain("HUL-47");
    for (const key of ["HUL-45", "HUL-46", "HUL-47"]) expect(marker.title).toContain(key);
    expect(marker.title).not.toContain("HUL-48");
  });

  it("still names the blocked sub-task when the parent is Blocked itself", () => {
    render(<SubTaskBlocked issue={parent("blocked", [sub("HUL-44", "done"), sub("HUL-45", "blocked")])} />);
    const marker = chip();
    expect(marker).not.toBeNull();
    expect(marker!.textContent).toBe("Blocked: HUL-45");
    expect(marker!.title).toContain("HUL-45");
  });

  it("draws nothing when no sub-task is blocked", () => {
    const { container } = render(<SubTaskBlocked issue={parent("in_progress", [sub("HUL-45", "in_review"), sub("HUL-46", "done")])} />);
    expect(container.innerHTML).toBe("");
  });

  it("draws nothing for a task without sub-tasks", () => {
    const { container } = render(<SubTaskBlocked issue={parent("in_progress", [])} />);
    expect(container.innerHTML).toBe("");
  });
});

describe("a parent's card", () => {
  const signal = () => screen.getByRole("img", { name: "1 sub-task blocked" });

  it("carries no chip on a Blocked parent, and its marker names the blocked sub-task", () => {
    render(<TaskMeta issue={parent("blocked", [sub("HUL-45", "done"), sub("HUL-46", "blocked")])} onSubTasks={() => {}} />);
    expect(chip()).toBeNull();
    expect(signal().title).toBe("Blocked: HUL-46");
  });

  it("carries no chip for a blocked sub-task, and its marker names it", () => {
    render(<TaskMeta issue={parent("in_progress", [sub("HUL-45", "in_progress"), sub("HUL-46", "blocked")])} onSubTasks={() => {}} />);
    expect(chip()).toBeNull();
    expect(signal().title).toBe("Blocked: HUL-46");
  });
});
