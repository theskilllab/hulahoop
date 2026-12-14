/**
 * Tasks at a phone's width: a toolbar of Board | List, Filters and New task
 * over the project picker, a Filters sheet holding Parents | Flat and
 * Active | All, and a parent's marker opening a sheet of its sub-tasks. At
 * the Mac width the header and the marker's menu are as they were.
 */
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
}));

import { atPhoneWidth, resetWidth } from "../test/device";
import Tasks from "./Tasks";

const subs: SubTaskSummary[] = [
  { id: "id-111", key: "REL-111", title: "Write the schema", status: "done", assignee: null, currentRun: null },
  { id: "id-112", key: "REL-112", title: "Build the API", status: "in_progress", assignee: null, currentRun: null },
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
const children = subs.map((sub) => task(sub.id, sub.key, sub.title, { status: sub.status, parent: { id: "id-104", key: "REL-104" } } as never));
const issues = [parent, ...children, lone];

function setup(over: { showDone?: boolean; doneCount?: number } = {}) {
  const handlers = { onOpen: vi.fn(), onNew: vi.fn(), onShowDone: vi.fn(), onProjectFilter: vi.fn() };
  render(
    <Tasks
      workspaceId="w1"
      issues={issues}
      projects={[{ id: "p1", name: "Hulahoop", prefix: "HUL" }] as never[]}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={handlers.onProjectFilter}
      showDone={over.showDone ?? false}
      onShowDone={handlers.onShowDone}
      doneCount={over.doneCount ?? 4}
      openId={null}
      onOpen={handlers.onOpen}
      onNew={handlers.onNew}
      onChanged={() => {}}
    />,
  );
  return handlers;
}

/** The ids of the tasks drawn on the board or in the list. */
const drawn = () => [...document.querySelectorAll<HTMLElement>(".task-board [data-issue-id], .task-list [data-issue-id]")].map((node) => node.dataset.issueId);
const filters = () => screen.getByRole("button", { name: /^Filters/ });
const sheet = (name: string) => screen.getByRole("dialog", { name });

beforeAll(() => {
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});
beforeEach(() => localStorage.clear());
afterEach(() => resetWidth());

describe("Tasks on a phone", () => {
  beforeEach(() => atPhoneWidth());

  it("shows Board | List, Filters, New task, the project picker and the board", () => {
    setup();
    const layout = screen.getByRole("group", { name: "Layout" });
    expect(within(layout).getAllByRole("button").map((button) => button.textContent)).toEqual(["Board", "List"]);
    expect(filters().getAttribute("aria-haspopup")).toBe("dialog");
    expect(screen.getByRole("button", { name: "New task" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Project" })).toBeTruthy();
    expect(screen.getByRole("list", { name: "Board" })).toBeTruthy();
  });

  it("keeps Parents | Flat and Active | All out of the toolbar, in the Filters sheet", () => {
    setup();
    expect(screen.queryByRole("group", { name: "Sub-tasks" })).toBeNull();
    expect(screen.queryByRole("group", { name: "Which tasks" })).toBeNull();
  });

  it("shows the rows in List", async () => {
    setup();
    await userEvent.click(within(screen.getByRole("group", { name: "Layout" })).getByRole("button", { name: "List" }));
    expect(screen.queryByRole("list", { name: "Board" })).toBeNull();
    expect(drawn()).toEqual(expect.arrayContaining(["id-104", "id-105"]));
  });

  it("opens the Filters sheet with Parents | Flat and Active | All", async () => {
    setup();
    await userEvent.click(filters());
    const filtersSheet = sheet("Filters");
    expect(within(filtersSheet).getByRole("group", { name: "Sub-tasks" })).toBeTruthy();
    expect(within(filtersSheet).getByText("Parents shows a marker for sub-tasks. Flat lists every task.")).toBeTruthy();
    const which = within(filtersSheet).getByRole("group", { name: "Which tasks" });
    expect(within(which).getByRole("button", { name: /^All/ }).textContent).toContain("+4");
  });

  it("adds the sub-tasks to the list with Flat and takes them out with Parents", async () => {
    setup();
    expect(drawn()).not.toContain("id-111");
    await userEvent.click(filters());
    const subTasks = within(sheet("Filters")).getByRole("group", { name: "Sub-tasks" });
    await userEvent.click(within(subTasks).getByRole("button", { name: "Flat" }));
    expect(drawn()).toEqual(expect.arrayContaining(["id-104", "id-111", "id-112", "id-105"]));
    expect(localStorage.getItem("hulahoop.tasks.subs")).toBe("flat");
    await userEvent.click(within(subTasks).getByRole("button", { name: "Parents" }));
    expect(drawn()).not.toContain("id-111");
    expect(drawn()).not.toContain("id-112");
    expect(drawn()).toEqual(expect.arrayContaining(["id-104", "id-105"]));
  });

  it("loads done tasks from All", async () => {
    const { onShowDone } = setup();
    await userEvent.click(filters());
    const which = within(sheet("Filters")).getByRole("group", { name: "Which tasks" });
    await userEvent.click(within(which).getByRole("button", { name: /^All/ }));
    expect(onShowDone).toHaveBeenCalledWith(true);
  });

  it("closes the sheet from Done", async () => {
    setup();
    await userEvent.click(filters());
    await userEvent.click(within(sheet("Filters")).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Filters" })).toBeNull();
  });

  it("counts the filters that are on in the Filters pill", async () => {
    setup();
    expect(filters().getAttribute("aria-pressed")).toBe("false");
    expect(filters().textContent).not.toMatch(/\d/);
    await userEvent.click(filters());
    await userEvent.click(within(within(sheet("Filters")).getByRole("group", { name: "Sub-tasks" })).getByRole("button", { name: "Flat" }));
    expect(filters().getAttribute("aria-pressed")).toBe("true");
    expect(filters().textContent).toMatch(/1/);
  });

  it("counts All as a filter that is on", () => {
    setup({ showDone: true });
    expect(filters().getAttribute("aria-pressed")).toBe("true");
    expect(filters().textContent).toMatch(/1/);
  });

  it("opens a sheet of a parent's sub-tasks from its marker, not the parent", async () => {
    const { onOpen } = setup();
    await userEvent.click(screen.getByRole("button", { name: "1 of 2 sub-tasks done. Show the list" }));
    const list = sheet("REL-104 sub-tasks");
    expect(within(list).getByRole("button", { name: /Write the schema/ })).toBeTruthy();
    expect(within(list).getByRole("button", { name: /Build the API/ })).toBeTruthy();
    expect(within(list).getByRole("button", { name: "Open REL-104" })).toBeTruthy();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("opens the picked sub-task and closes the sheet", async () => {
    const { onOpen } = setup();
    await userEvent.click(screen.getByRole("button", { name: "1 of 2 sub-tasks done. Show the list" }));
    await userEvent.click(within(sheet("REL-104 sub-tasks")).getByRole("button", { name: /Build the API/ }));
    expect(onOpen).toHaveBeenCalledWith("id-112");
    expect(onOpen).not.toHaveBeenCalledWith("id-104");
    expect(screen.queryByRole("dialog", { name: "REL-104 sub-tasks" })).toBeNull();
  });

  it("opens the parent from the sheet's last row", async () => {
    const { onOpen } = setup();
    await userEvent.click(screen.getByRole("button", { name: "1 of 2 sub-tasks done. Show the list" }));
    await userEvent.click(within(sheet("REL-104 sub-tasks")).getByRole("button", { name: "Open REL-104" }));
    expect(onOpen).toHaveBeenCalledWith("id-104");
  });

  it("asks for the New task sheet from New task", async () => {
    const { onNew } = setup();
    await userEvent.click(screen.getByRole("button", { name: "New task" }));
    expect(onNew).toHaveBeenCalledTimes(1);
  });
});

describe("Tasks at the Mac width", () => {
  it("keeps the header's controls and has no Filters pill", () => {
    setup();
    expect(screen.getByRole("group", { name: "Layout" })).toBeTruthy();
    expect(screen.getByRole("group", { name: "Sub-tasks" })).toBeTruthy();
    expect(screen.getByRole("group", { name: "Which tasks" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Filters/ })).toBeNull();
  });

  it("opens the marker's menu, not a sheet", async () => {
    setup();
    await userEvent.click(screen.getByRole("button", { name: "1 of 2 sub-tasks done. Show the list" }));
    expect(screen.getByRole("menu", { name: "Sub-tasks of REL-104" })).toBeTruthy();
    expect(screen.queryByRole("dialog", { name: "REL-104 sub-tasks" })).toBeNull();
  });
});
