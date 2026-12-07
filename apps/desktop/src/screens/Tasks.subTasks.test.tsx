import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "../api";

const { loadBoard } = vi.hoisted(() => ({ loadBoard: vi.fn() }));
vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
  loadBoard,
}));

import Tasks from "./Tasks";

// Contract: the "Done when" list of HUL-121 (sub-tasks on the board and in the
// list), as the plan's tests 1-6 spell it out. The sample is the prototype's:
// REL-104 with four sub-tasks, REL-111 to REL-114.

const running = { id: "r1", agentId: "a1", status: "running", waitReason: null } as SubTaskSummary["currentRun"];
const ada = { type: "agent", id: "a1", name: "Ada" };

const subs: SubTaskSummary[] = [
  { id: "id-111", key: "REL-111", title: "Write the schema", status: "done", assignee: null, currentRun: null },
  { id: "id-112", key: "REL-112", title: "Build the API", status: "in_progress", assignee: ada, currentRun: running },
  { id: "id-113", key: "REL-113", title: "Wire the app", status: "blocked", assignee: null, currentRun: null },
  { id: "id-114", key: "REL-114", title: "Check the docs", status: "in_review", assignee: null, currentRun: null },
] as SubTaskSummary[];

const task = (id: string, key: string, title: string, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({
    id,
    key,
    title,
    status: "todo",
    priority: "medium",
    projectId: null,
    milestoneId: null,
    labels: [],
    assignee: null,
    currentRun: null,
    moves: [],
    parent: null,
    subTasks: [],
    ...over,
  }) as unknown as IssueSummary;

const parent = task("id-104", "REL-104", "Ship the release", { status: "in_progress", subTasks: subs });
const lone = task("id-105", "REL-105", "Fix the footer");
const children = subs.map((sub) =>
  task(sub.id, sub.key, sub.title, { status: sub.status, parent: { id: "id-104", key: "REL-104" } }),
);
/** What App loads: every task, sub-tasks included. */
const flat = [parent, ...children, lone];
/** What the server answers to `topLevel: true`. */
const topLevel = [parent, lone];

function setup(issues: IssueSummary[], layout: "board" | "list" = "list") {
  localStorage.setItem("hulahoop.tasks.layout", layout);
  const onOpen = vi.fn();
  render(
    <Tasks
      workspaceId="w1"
      issues={issues}
      projects={[]}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onNewArtifact={() => {}}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={null}
      onOpen={onOpen}
      onNew={() => {}}
      onChanged={() => {}}
    />,
  );
  return onOpen;
}

const drawnIds = () => [...document.querySelectorAll<HTMLElement>("[data-issue-id]")].map((el) => el.dataset.issueId);
const switchGroup = () => screen.queryByRole("group", { name: "Sub-tasks" });
const row = (id: string) => document.querySelector<HTMLElement>(`[data-issue-id="${id}"]`) as HTMLElement;
const markerOf = (id: string) => within(row(id)).getByRole("button", { name: /sub-tasks? done/ });

beforeEach(() => {
  localStorage.clear();
  loadBoard.mockResolvedValue(topLevel);
});

describe("1. no sub-task in the workspace", () => {
  it("has no Parents | Flat switch and sends no top-level request", () => {
    setup([task("id-1", "HUL-1", "One"), task("id-2", "HUL-2", "Two")]);
    expect(switchGroup()).toBeNull();
    expect(screen.queryByRole("button", { name: "Parents" })).toBeNull();
    expect(loadBoard).not.toHaveBeenCalled();
    expect(drawnIds()).toEqual(["id-1", "id-2"]);
  });

  it("shows the switch, Parents pressed by default, once a sub-task exists", async () => {
    setup(flat);
    const group = await screen.findByRole("group", { name: "Sub-tasks" });
    expect(within(group).getByRole("button", { name: "Parents" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(group).getByRole("button", { name: "Flat" }).getAttribute("aria-pressed")).toBe("false");
  });
});

describe("2. Parents hides sub-tasks, Flat shows them", () => {
  for (const layout of ["list", "board"] as const) {
    it(`in the ${layout}`, async () => {
      setup(flat, layout);
      await waitFor(() => expect(drawnIds()).toContain("id-104"));
      for (const sub of subs) expect(screen.queryByText(sub.title)).toBeNull();
      expect(screen.getByText("Fix the footer")).toBeTruthy();

      await userEvent.click(screen.getByRole("button", { name: "Flat" }));
      for (const sub of subs) expect(screen.getByText(sub.title)).toBeTruthy();
      expect(localStorage.getItem("hulahoop.tasks.subs")).toBe("flat");
    });
  }

  it("remembers Flat across a remount", () => {
    localStorage.setItem("hulahoop.tasks.subs", "flat");
    localStorage.setItem("hulahoop.tasks.layout", "list");
    setup(flat);
    expect(screen.getByRole("button", { name: "Flat" }).getAttribute("aria-pressed")).toBe("true");
    for (const sub of subs) expect(screen.getByText(sub.title)).toBeTruthy();
    expect(loadBoard).not.toHaveBeenCalled();
  });

  it("puts the parent's card in the column of its own status", async () => {
    setup(flat, "board");
    await waitFor(() => expect(drawnIds()).toContain("id-104"));
    const column = screen.getByRole("listitem", { name: /In progress/ });
    expect(within(column).getByText("Ship the release")).toBeTruthy();
  });

  it("keeps counting every open task in the header", async () => {
    setup(flat);
    await waitFor(() => expect(drawnIds()).toContain("id-104"));
    expect(screen.getByText(/^5 open/)).toBeTruthy();
  });
});

describe("3. the marker on a parent", () => {
  for (const layout of ["list", "board"] as const) {
    it(`shows the count, the ticks in order and each signal, in the ${layout}`, async () => {
      setup(flat, layout);
      await waitFor(() => expect(drawnIds()).toContain("id-104"));
      const marker = markerOf("id-104");
      expect(marker.textContent).toContain("1/4");
      expect([...marker.querySelectorAll(".sm-bar i")].map((tick) => tick.className)).toEqual([
        "done",
        "in_progress",
        "blocked",
        "in_review",
      ]);
      expect(within(marker).getByRole("img", { name: "1 sub-task blocked" })).toBeTruthy();
      expect(within(marker).getByRole("img", { name: "1 sub-task in review" })).toBeTruthy();
      expect(within(marker).getByLabelText("An agent is working on a sub-task")).toBeTruthy();
    });
  }

  it("is not on a task without sub-tasks", async () => {
    setup(flat);
    await waitFor(() => expect(drawnIds()).toContain("id-105"));
    expect(within(row("id-105")).queryByRole("button", { name: /sub-tasks? done/ })).toBeNull();
  });

  it("counts the parent's nested sub-tasks from the top-level answer", async () => {
    const answered = task("id-104", "REL-104", "Ship the release", { status: "in_progress", subTasks: subs.slice(0, 2) });
    loadBoard.mockResolvedValue([answered, lone]);
    setup(flat);
    await waitFor(() => expect(markerOf("id-104").textContent).toContain("1/2"));
  });
});

describe("4. the marker's menu", () => {
  const lines = [
    "REL-111 · Done · Unassigned · Write the schema",
    "REL-112 · In progress · Ada · Build the API",
    "REL-113 · Blocked · Unassigned · Wire the app",
    "REL-114 · In review · Unassigned · Check the docs",
  ];

  it("lists the sub-tasks and opens the one clicked", async () => {
    const onOpen = setup(flat);
    await waitFor(() => expect(drawnIds()).toContain("id-104"));
    await userEvent.click(markerOf("id-104"));
    expect(onOpen).not.toHaveBeenCalled();
    const menu = screen.getByRole("menu", { name: "Sub-tasks of REL-104" });
    expect(within(menu).getByText(/1 of 4 done/)).toBeTruthy();
    const items = within(menu).getAllByRole("menuitem").map((item) => item.textContent);
    expect(items.slice(0, 4)).toEqual(lines);
    expect(items).toContain("Open REL-104");
    await userEvent.click(within(menu).getByRole("menuitem", { name: lines[2] }));
    expect(onOpen).toHaveBeenCalledWith("id-113");
    expect(screen.queryByRole("menu", { name: "Sub-tasks of REL-104" })).toBeNull();
  });

  it("works from the keyboard: Enter opens it, arrows move, Enter picks", async () => {
    const onOpen = setup(flat, "board");
    await waitFor(() => expect(drawnIds()).toContain("id-104"));
    markerOf("id-104").focus();
    await userEvent.keyboard("{Enter}");
    expect(onOpen).not.toHaveBeenCalled();
    const menu = screen.getByRole("menu", { name: "Sub-tasks of REL-104" });
    expect(document.activeElement).toBe(within(menu).getByRole("menuitem", { name: lines[0] }));
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(onOpen).toHaveBeenCalledWith("id-112");
  });
});

describe("5. the right-click entries", () => {
  it("offers Add or link sub-tasks… on a top-level task and opens its panel", async () => {
    const onOpen = setup(flat);
    await waitFor(() => expect(drawnIds()).toContain("id-105"));
    await userEvent.pointer({ keys: "[MouseRight]", target: row("id-105") });
    const menu = screen.getByRole("menu", { name: "Actions for REL-105" });
    expect(within(menu).queryByRole("menuitem", { name: /Open parent/ })).toBeNull();
    await userEvent.click(within(menu).getByRole("menuitem", { name: "Add or link sub-tasks…" }));
    expect(onOpen).toHaveBeenCalledWith("id-105");
  });

  it("offers Open parent on a sub-task in Flat and opens the parent's panel", async () => {
    localStorage.setItem("hulahoop.tasks.subs", "flat");
    const onOpen = setup(flat);
    await userEvent.pointer({ keys: "[MouseRight]", target: row("id-112") });
    const menu = screen.getByRole("menu", { name: "Actions for REL-112" });
    expect(within(menu).queryByRole("menuitem", { name: "Add or link sub-tasks…" })).toBeNull();
    await userEvent.click(within(menu).getByRole("menuitem", { name: "Open parent REL-104" }));
    expect(onOpen).toHaveBeenCalledWith("id-104");
  });
});

describe("6. Parents asks the server for top-level tasks", () => {
  it("calls loadBoard with topLevel and draws exactly its answer", async () => {
    setup(flat);
    await waitFor(() => expect(drawnIds().sort()).toEqual(["id-104", "id-105"]));
    expect(loadBoard).toHaveBeenCalledWith("w1", false, true);
  });

  it("draws no sub-task the answer leaves out, even though the flat list has it", async () => {
    setup(flat, "board");
    await waitFor(() => expect(drawnIds()).toContain("id-104"));
    expect(drawnIds()).not.toContain("id-111");
    expect(drawnIds().sort()).toEqual(["id-104", "id-105"]);
  });

  it("asks for all tasks in Flat, with no top-level request", async () => {
    setup(flat);
    await waitFor(() => expect(drawnIds()).toContain("id-104"));
    loadBoard.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Flat" }));
    expect(drawnIds().sort()).toEqual(flat.map((entry) => entry.id).sort());
    expect(loadBoard).not.toHaveBeenCalled();
  });
});
