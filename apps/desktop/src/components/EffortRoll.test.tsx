import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ISSUE_DETAIL_FIELDS, ISSUE_SUMMARY_FIELDS, type Issue, type IssueStats, type Run } from "../api";
import { familyRan, shownRuns, shownStats, taskOfRun } from "../effortRoll";
import EffortRoll from "./EffortRoll";

afterEach(cleanup);

const zero: IssueStats = { runs: 0, failedRuns: 0, turns: 0, toolCalls: 0, tokens: 0, apiEquivalentUsd: 0, activeMinutes: 0 };
const own: IssueStats = { runs: 1, failedRuns: 0, turns: 2, toolCalls: 5, tokens: 120, apiEquivalentUsd: 0.25, activeMinutes: 10 };
const basket: IssueStats = { runs: 2, failedRuns: 1, turns: 4, toolCalls: 9, tokens: 1215, apiEquivalentUsd: 0.625, activeMinutes: 20 };
const total: IssueStats = { runs: 3, failedRuns: 1, turns: 6, toolCalls: 14, tokens: 1335, apiEquivalentUsd: 0.875, activeMinutes: 30 };

const run = (id: string, issueId: string) => ({ id, issueId, agentId: "a1", status: "succeeded", createdAt: "2026-01-01T00:00:00Z" }) as unknown as Run;

/** HUL-1 with sub-tasks HUL-2 (two runs, one failed) and HUL-3 (none). */
const parent = (over: Partial<Issue> = {}) =>
  ({
    id: "p1",
    key: "HUL-1",
    title: "Checkout",
    status: "in_progress",
    stats: own,
    runs: [run("r1", "p1")],
    subTaskRuns: [run("r2", "s1")],
    subTasks: [
      { id: "s1", key: "HUL-2", title: "Basket", status: "done" },
      { id: "s2", key: "HUL-3", title: "Payment", status: "todo" },
    ],
    effort: {
      total,
      tasks: [
        { issue: { id: "p1", key: "HUL-1", title: "Checkout", status: "in_progress" }, stats: own },
        { issue: { id: "s1", key: "HUL-2", title: "Basket", status: "done" }, stats: basket },
        { issue: { id: "s2", key: "HUL-3", title: "Payment", status: "todo" }, stats: zero },
      ],
    },
    ...over,
  }) as unknown as Issue;

/** A task with no sub-tasks, as the detail query gives it: one row. */
const alone = () =>
  parent({
    subTasks: [],
    subTaskRuns: [],
    effort: { total: own, tasks: [{ issue: { id: "p1", key: "HUL-1", title: "Checkout", status: "in_progress" }, stats: own }] },
  } as unknown as Partial<Issue>);

const show = (issue: Issue, mode: "all" | "this" = "all", onMode = vi.fn(), onOpen = vi.fn()) => {
  render(<EffortRoll issue={issue} mode={mode} onMode={onMode} onOpen={onOpen} />);
  return { onMode, onOpen };
};

const strip = () => document.querySelector("dl.effort") as HTMLElement;
const stripValue = (term: string) => {
  const dt = Array.from(strip().querySelectorAll("dt")).find((node) => node.textContent === term);
  return (dt?.nextElementSibling as HTMLElement).textContent;
};
const table = () => screen.queryByRole("group", { name: "Runs and cost by task" });
const rows = () => Array.from(document.querySelectorAll(".roll .roll-row:not(.roll-head)")) as HTMLElement[];
const nums = (row: HTMLElement) => Array.from(row.querySelectorAll(".roll-num")).map((cell) => cell.textContent?.trim());

describe("Done when 1: a task with no sub-tasks", () => {
  it("has no switch and no table, and the strip shows its own stats", () => {
    show(alone());
    expect(screen.queryByRole("group", { name: "What the effort covers" })).toBeNull();
    expect(screen.queryByRole("button", { name: "With sub-tasks" })).toBeNull();
    expect(table()).toBeNull();
    expect(stripValue("Turns")).toBe("2");
  });
});

describe("Done when 2: a parent", () => {
  it("offers With sub-tasks | This task only and shows the totals with sub-tasks", () => {
    const { onMode } = show(parent());
    const choice = screen.getByRole("group", { name: "What the effort covers" });
    expect(within(choice).getByRole("button", { name: "With sub-tasks" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(choice).getByRole("button", { name: "This task only" }).getAttribute("aria-pressed")).toBe("false");
    expect(stripValue("Turns")).toBe("6");
    expect(stripValue("Runs")).toContain("3");
    expect(stripValue("Runs")).toContain("1 failed");
    expect(screen.getByText(/Effort across HUL-1 and its 2 sub-tasks/)).toBeTruthy();

    fireEvent.click(within(choice).getByRole("button", { name: "This task only" }));
    expect(onMode).toHaveBeenCalledWith("this");
  });

  it("shows only the task's own stats and no table on This task only", () => {
    show(parent(), "this");
    expect(screen.getByRole("button", { name: "This task only" }).getAttribute("aria-pressed")).toBe("true");
    expect(table()).toBeNull();
    expect(stripValue("Turns")).toBe("2");
    expect(screen.getByText(/Effort on HUL-1 only/)).toBeTruthy();
  });
});

describe("Done when 3: the table's columns", () => {
  it("are Task, Runs, Turns, Tokens, Cost, in that order, with no Share", () => {
    show(parent());
    expect(table()).not.toBeNull();
    const head = document.querySelector(".roll .roll-head") as HTMLElement;
    expect(head.getAttribute("aria-hidden")).toBe("true");
    expect(Array.from(head.children).map((cell) => cell.textContent?.trim())).toEqual(["Task", "Runs", "Turns", "Tokens", "Cost"]);
    expect(document.body.textContent).not.toMatch(/share/i);
    expect(document.querySelector(".roll-share")).toBeNull();
  });

  it("has one row per task: This task first, then the sub-tasks in their order", () => {
    const { onOpen } = show(parent());
    const [first, second, third] = rows();
    expect(rows()).toHaveLength(3);
    expect(first.tagName).not.toBe("BUTTON");
    expect(first.textContent).toContain("This task");
    expect(nums(first)).toEqual(["1", "2", "120", "$0.25"]);
    expect(second.tagName).toBe("BUTTON");
    expect(second.textContent).toContain("HUL-2");
    expect(second.textContent).toContain("Basket");
    expect(second.querySelector("svg")).not.toBeNull();
    expect(third.textContent).toContain("HUL-3");

    fireEvent.click(screen.getByRole("button", { name: /^Open HUL-2, Basket: 2 runs, \$0\.63$/ }));
    expect(onOpen).toHaveBeenCalledWith("s1");
  });
});

describe("Done when 4: empty and failed rows", () => {
  it("shows a dash in each number column for a sub-task with no runs", () => {
    show(parent());
    expect(nums(rows()[2])).toEqual(["–", "–", "–", "–"]);
  });

  it("notes failed runs under the count", () => {
    show(parent());
    const failed = rows()[1].querySelector("em.roll-fail") as HTMLElement;
    expect(failed.textContent).toBe("1 failed");
    expect(rows()[0].querySelector(".roll-fail")).toBeNull();
  });
});

describe("effortRoll", () => {
  it("shows the total and every run with sub-tasks, and only the task's own on This task only", () => {
    const issue = parent();
    expect(shownStats(issue, "all")).toBe(total);
    expect(shownStats(issue, "this")).toBe(own);
    expect(shownRuns(issue, "all").map((r) => r.id).sort()).toEqual(["r1", "r2"]);
    expect(shownRuns(issue, "this").map((r) => r.id)).toEqual(["r1"]);
    expect(shownStats(alone(), "all")).toBe(own);
    expect(shownRuns(alone(), "all").map((r) => r.id)).toEqual(["r1"]);
  });

  it("names the sub-task a run belongs to, and nothing for the task's own run", () => {
    const issue = parent();
    expect(taskOfRun(issue, run("r2", "s1"))).toMatchObject({ id: "s1", key: "HUL-2", title: "Basket" });
    expect(taskOfRun(issue, run("r1", "p1"))).toBeNull();
  });
});

describe("the detail query", () => {
  const flat = (fields: string) => fields.replace(/\s+/g, " ");
  /** The selection of a top-level field, braces balanced. */
  const selection = (fields: string, name: string) => {
    const start = flat(fields).search(new RegExp(`(^| )${name} \\{`));
    if (start < 0) return null;
    const text = flat(fields).slice(start);
    let depth = 0;
    for (let i = text.indexOf("{"); i < text.length; i++) {
      if (text[i] === "{") depth++;
      if (text[i] === "}" && --depth === 0) return text.slice(0, i + 1);
    }
    return null;
  };

  it("asks for the effort and the sub-tasks' runs with their task", () => {
    expect(flat(ISSUE_DETAIL_FIELDS)).toMatch(/effort \{ total \{[^}]*\bruns failedRuns turns toolCalls tokens apiEquivalentUsd\b/);
    expect(flat(ISSUE_DETAIL_FIELDS)).toMatch(/tasks \{ issue \{ id key title status \} stats \{/);
    expect(selection(ISSUE_DETAIL_FIELDS, "subTaskRuns")).toMatch(/\bissueId\b/);
    expect(selection(ISSUE_DETAIL_FIELDS, "runs")).toMatch(/\bissueId\b/);
  });

  it("keeps the board's summary query free of them", () => {
    expect(ISSUE_SUMMARY_FIELDS).not.toMatch(/\beffort\b/);
    expect(ISSUE_SUMMARY_FIELDS).not.toMatch(/\bsubTaskRuns\b/);
  });
});

/** HUL-1 and its two sub-tasks before any of them has run. */
const unrun = () =>
  parent({
    stats: zero,
    runs: [],
    subTaskRuns: [],
    effort: {
      total: zero,
      tasks: [
        { issue: { id: "p1", key: "HUL-1", title: "Checkout", status: "todo" }, stats: zero },
        { issue: { id: "s1", key: "HUL-2", title: "Basket", status: "todo" }, stats: zero },
        { issue: { id: "s2", key: "HUL-3", title: "Payment", status: "todo" }, stats: zero },
      ],
    },
  } as unknown as Partial<Issue>);

/** The same family once HUL-2 has had one run; HUL-1 itself has none. */
const oneSubRan = () =>
  parent({
    stats: zero,
    runs: [],
    subTaskRuns: [run("r2", "s1")],
    effort: {
      total: own,
      tasks: [
        { issue: { id: "p1", key: "HUL-1", title: "Checkout", status: "todo" }, stats: zero },
        { issue: { id: "s1", key: "HUL-2", title: "Basket", status: "in_progress" }, stats: own },
        { issue: { id: "s2", key: "HUL-3", title: "Payment", status: "todo" }, stats: zero },
      ],
    },
  } as unknown as Partial<Issue>);

describe("the roll-up appears with the family's first run", () => {
  it("shows no line, no switch, no strip and no table while no task in the family has run", () => {
    for (const mode of ["all", "this"] as const) {
      show(unrun(), mode);
      expect(screen.queryByRole("group", { name: "What the effort covers" }), mode).toBeNull();
      expect(document.body.textContent, mode).not.toMatch(/Effort across|Effort on/);
      expect(table(), mode).toBeNull();
      expect(document.querySelector("dl.effort"), mode).toBeNull();
      cleanup();
    }
  });

  it("shows the line, the switch, the strip and the table, directly under the strip, after one sub-task runs", () => {
    show(oneSubRan());
    expect(screen.getByRole("group", { name: "What the effort covers" })).toBeTruthy();
    expect(screen.getByText(/Effort across HUL-1 and its 2 sub-tasks/)).toBeTruthy();
    expect(stripValue("Runs")).toContain("1");
    expect(table()).not.toBeNull();
    expect(strip().nextElementSibling).toBe(table());
    expect(rows()).toHaveLength(3);
    expect(nums(rows()[0])).toEqual(["–", "–", "–", "–"]);
    expect(nums(rows()[1])).toEqual(["1", "2", "120", "$0.25"]);
    expect(nums(rows()[2])).toEqual(["–", "–", "–", "–"]);
  });

  it("keeps the switch on This task only, with no table and no strip when the task itself has not run", () => {
    show(oneSubRan(), "this");
    expect(screen.getByRole("button", { name: "This task only" }).getAttribute("aria-pressed")).toBe("true");
    expect(table()).toBeNull();
    expect(document.querySelector("dl.effort")).toBeNull();
  });

  it("familyRan is true only for a task with sub-tasks and a run among them", () => {
    expect(familyRan(alone())).toBe(false);
    expect(familyRan(unrun())).toBe(false);
    expect(familyRan(oneSubRan())).toBe(true);
    expect(familyRan(parent())).toBe(true);
  });
});
