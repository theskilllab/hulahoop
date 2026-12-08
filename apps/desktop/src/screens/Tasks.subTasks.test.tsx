import { render, screen, waitFor, within, type RenderResult } from "@testing-library/react";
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
// list), as the plan's tests 1-6 spell it out, and of the task that draws Parents
// from the app's one list: no request of its own (`loadBoard` is never called),
// exactly the top-level tasks, and a sub-task whose parent is not shown as its own
// card. The sample is the prototype's: REL-104 with four sub-tasks, REL-111 to REL-114.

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

function tasksScreen(issues: IssueSummary[], onOpen: (id: string | null) => void, projectFilter: string[] = []) {
  return (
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
      projectFilter={projectFilter}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={null}
      onOpen={onOpen}
      onNew={() => {}}
      onChanged={() => {}}
    />
  );
}

function setup(issues: IssueSummary[], layout: "board" | "list" = "list", projectFilter: string[] = []) {
  localStorage.setItem("hulahoop.tasks.layout", layout);
  const onOpen = vi.fn();
  render(tasksScreen(issues, onOpen, projectFilter));
  return onOpen;
}

const drawnIds = () => [...document.querySelectorAll<HTMLElement>("[data-issue-id]")].map((el) => el.dataset.issueId);
const switchGroup = () => screen.queryByRole("group", { name: "Sub-tasks" });
const row = (id: string) => document.querySelector<HTMLElement>(`[data-issue-id="${id}"]`) as HTMLElement;
const markerOf = (id: string) => within(row(id)).getByRole("button", { name: /sub-tasks? done/ });

beforeEach(() => {
  localStorage.clear();
  // Parents must not ask; were it to, its answer never lands and nothing is drawn.
  loadBoard.mockReturnValue(new Promise(() => {}));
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

  it("counts the sub-tasks the parent carries in the list", () => {
    const carried = task("id-104", "REL-104", "Ship the release", { status: "in_progress", subTasks: subs.slice(0, 2) });
    setup([carried, ...children, lone]);
    expect(markerOf("id-104").textContent).toContain("1/2");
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

describe("6. Parents is drawn from the list", () => {
  for (const layout of ["list", "board"] as const) {
    it(`draws exactly the parent and the lone task at once, with no request, in the ${layout}`, () => {
      setup(flat, layout);
      expect(drawnIds().sort()).toEqual(["id-104", "id-105"]);
      expect(loadBoard).not.toHaveBeenCalled();
    });
  }

  it("draws every task in Flat and never asks the server in either mode", async () => {
    setup(flat);
    expect(drawnIds().sort()).toEqual(["id-104", "id-105"]);
    await userEvent.click(screen.getByRole("button", { name: "Flat" }));
    expect(drawnIds().sort()).toEqual(flat.map((entry) => entry.id).sort());
    await userEvent.click(screen.getByRole("button", { name: "Parents" }));
    expect(drawnIds().sort()).toEqual(["id-104", "id-105"]);
    expect(loadBoard).not.toHaveBeenCalled();
  });

  it("is gone as a hook of its own: there is no boardTasks module", () => {
    expect(Object.keys(import.meta.glob("../boardTasks.{ts,tsx}"))).toEqual([]);
  });
});

describe("7. a sub-task whose parent is not shown", () => {
  // In Active a done parent is not loaded; its open sub-task must not vanish.
  const orphan = task("id-120", "REL-120", "Tidy the changelog", { parent: { id: "id-119", key: "REL-119" } });

  for (const layout of ["list", "board"] as const) {
    it(`is its own card when its parent is not loaded, in the ${layout}`, () => {
      setup([...flat, orphan], layout);
      expect(drawnIds().sort()).toEqual(["id-104", "id-105", "id-120"]);
      expect(screen.getByText("Tidy the changelog")).toBeTruthy();
    });
  }

  it("is its own card when the project filter leaves its parent out", () => {
    const inB = (entry: IssueSummary) => ({ ...entry, projectId: "p-b" }) as IssueSummary;
    const inA = { ...parent, projectId: "p-a" } as IssueSummary;
    const issues = [inA, inB(children[1]), inB(children[2]), { ...lone, projectId: "p-a" } as IssueSummary];
    setup(issues, "list", ["p-b"]);
    expect(drawnIds().sort()).toEqual(["id-112", "id-113"]);
  });
});

describe("8. refreshes of the app", () => {
  it("keep the cards drawn after every new list, with nothing to wait for", () => {
    localStorage.setItem("hulahoop.tasks.layout", "board");
    const onOpen = vi.fn();
    const view: RenderResult = render(tasksScreen([...flat], onOpen));
    expect(drawnIds().sort()).toEqual(["id-104", "id-105"]);
    for (let refresh = 0; refresh < 5; refresh += 1) {
      view.rerender(tasksScreen(flat.map((entry) => ({ ...entry })), onOpen));
      expect(drawnIds().sort(), `after refresh ${refresh + 1}`).toEqual(["id-104", "id-105"]);
    }
    expect(loadBoard).not.toHaveBeenCalled();
  });
});
