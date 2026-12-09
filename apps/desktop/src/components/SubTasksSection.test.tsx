import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Issue, IssueSummary, SubTaskSummary } from "../api";
import type { Column } from "./TaskBoard";

const subApi = vi.hoisted(() => ({
  createSubTask: vi.fn(),
  linkSubTask: vi.fn(),
  detachSubTask: vi.fn(),
  reorderSubTasks: vi.fn(),
  undoCreatedSubTask: vi.fn(),
}));

vi.mock("../subTaskApi", () => subApi);

import SubTasksSection from "./SubTasksSection";

const columns: Column[] = [
  { status: "todo", title: "To do", owner: "human" },
  { status: "in_progress", title: "In progress", owner: "agent" },
  { status: "done", title: "Done", owner: "human" },
];

const sub = (id: string, key: string, title: string, status = "todo") =>
  ({ id, key, title, status, priority: "medium", assignee: null, currentRun: null }) as unknown as SubTaskSummary;

const subs = [sub("s1", "HUL-2", "First step"), sub("s2", "HUL-3", "Second step", "done"), sub("s3", "HUL-4", "Third step")];

const parentIssue = (subTasks: SubTaskSummary[] = subs) =>
  ({
    id: "p",
    key: "HUL-1",
    title: "The parent",
    projectId: "proj",
    status: "in_progress",
    priority: "high",
    parent: null,
    subTasks,
  }) as unknown as Issue;

const summary = (over: Partial<IssueSummary> & { id: string; key: string }) =>
  ({ title: over.key, status: "todo", projectId: "proj", parent: null, subTasks: [], ...over }) as unknown as IssueSummary;

function setup(issue: Issue = parentIssue(), issues: IssueSummary[] = []) {
  const props = {
    onOpen: vi.fn(),
    onChanged: vi.fn().mockResolvedValue(undefined),
    onSaved: vi.fn(),
    onError: vi.fn(),
  };
  const view = render(<SubTasksSection issue={issue} issues={issues} columns={columns} {...props} />);
  return { ...props, ...view };
}

const rowKeys = () => Array.from(document.querySelectorAll<HTMLElement>(".mt-row[data-sub]")).map((row) => row.dataset.sub);
const row = (id: string) => document.querySelector<HTMLElement>(`.mt-row[data-sub="${id}"]`)!;
const openButton = (key: string) => screen.getByRole("button", { name: new RegExp(`^Open ${key},`) });
const field = () => screen.getByRole("combobox") as HTMLInputElement;
/** The undo the last `onSaved` call carried. */
const lastUndo = (onSaved: ReturnType<typeof vi.fn>) => onSaved.mock.calls.at(-1)?.[1] as () => Promise<void> | void;

beforeEach(() => {
  subApi.createSubTask.mockResolvedValue({ id: "new", key: "HUL-9" });
  subApi.linkSubTask.mockResolvedValue({ issue: { id: "x", key: "HUL-20" }, movedFrom: null });
  subApi.detachSubTask.mockResolvedValue(undefined);
  subApi.reorderSubTasks.mockResolvedValue(undefined);
  subApi.undoCreatedSubTask.mockResolvedValue(undefined);
});

// Done when 1: a parent's panel lists its sub-tasks in order, and a row opens its sub-task.
describe("the Sub-tasks section lists the parent's sub-tasks", () => {
  it("draws one row per sub-task, in the parent's order", () => {
    setup();
    expect(rowKeys()).toEqual(["s1", "s2", "s3"]);
    expect(row("s1").textContent).toContain("HUL-2");
    expect(row("s1").textContent).toContain("First step");
  });

  it("shows every row the parent's priority, the one a sub-task ranks by", () => {
    setup();
    const label = within(row("s1")).getByRole("img", { name: /^Priority:/ }).getAttribute("aria-label");
    expect(label).toBe("Priority: High");
  });

  it("heads the section with how many are done, and a progress bar", () => {
    setup();
    expect(document.body.textContent).toMatch(/Sub-tasks\s*·\s*1 of 3 done/);
    expect(screen.getByRole("progressbar", { name: "Sub-tasks done" })).toBeTruthy();
  });

  it("opens a sub-task when its row is clicked", async () => {
    const { onOpen } = setup();
    await userEvent.click(openButton("HUL-3"));
    expect(onOpen).toHaveBeenCalledWith("s2");
  });

  it("says how to split the task when it has no sub-tasks", () => {
    setup(parentIssue([]));
    expect(rowKeys()).toEqual([]);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(document.body.textContent).toContain("Split this into smaller tasks.");
  });
});

// Done when 2: drag, the keyboard and the right-click menu each change the
// order; the whole new order goes to the server, so a reload reads it back.
describe("reordering sub-tasks", () => {
  it("Alt+ArrowDown moves a row one place down and sends the whole order", async () => {
    setup();
    openButton("HUL-2").focus();
    await userEvent.keyboard("{Alt>}{ArrowDown}{/Alt}");
    expect(subApi.reorderSubTasks).toHaveBeenCalledWith("p", ["s2", "s1", "s3"]);
  });

  it("Alt+ArrowUp moves a row one place up", async () => {
    setup();
    openButton("HUL-4").focus();
    await userEvent.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(subApi.reorderSubTasks).toHaveBeenCalledWith("p", ["s1", "s3", "s2"]);
  });

  it("shows the new order at once and keeps focus on the moved row", async () => {
    subApi.reorderSubTasks.mockReturnValue(new Promise(() => {}));
    setup();
    openButton("HUL-2").focus();
    await userEvent.keyboard("{Alt>}{ArrowDown}{/Alt}");
    expect(rowKeys()).toEqual(["s2", "s1", "s3"]);
    await waitFor(() => expect(document.activeElement).toBe(openButton("HUL-2")));
  });

  it("sends nothing when a move would leave the list", async () => {
    setup();
    openButton("HUL-2").focus();
    await userEvent.keyboard("{Alt>}{ArrowUp}{/Alt}");
    openButton("HUL-4").focus();
    await userEvent.keyboard("{Alt>}{ArrowDown}{/Alt}");
    expect(subApi.reorderSubTasks).not.toHaveBeenCalled();
  });

  it("names the shortcut on the row", () => {
    setup();
    expect(openButton("HUL-2").getAttribute("aria-keyshortcuts")).toBe("Alt+ArrowUp Alt+ArrowDown");
  });

  it.each([
    ["Move up", "s3", ["s1", "s3", "s2"]],
    ["Move down", "s1", ["s2", "s1", "s3"]],
    ["Move to top", "s3", ["s3", "s1", "s2"]],
  ])("the right-click menu's %s sends the whole new order", async (label, id, order) => {
    setup();
    fireEvent.contextMenu(row(id));
    await userEvent.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: new RegExp(`^${label}`) }));
    expect(subApi.reorderSubTasks).toHaveBeenCalledWith("p", order);
  });

  it("the menu cannot move the first row up or to the top, nor the last row down", () => {
    setup();
    fireEvent.contextMenu(row("s1"));
    let menu = screen.getByRole("menu");
    expect((within(menu).getByRole("menuitem", { name: /^Move up/ }) as HTMLButtonElement).disabled).toBe(true);
    expect((within(menu).getByRole("menuitem", { name: /^Move to top/ }) as HTMLButtonElement).disabled).toBe(true);
    expect((within(menu).getByRole("menuitem", { name: /^Move down/ }) as HTMLButtonElement).disabled).toBe(false);
    fireEvent.keyDown(menu, { key: "Escape" });
    fireEvent.contextMenu(row("s3"));
    menu = screen.getByRole("menu");
    expect((within(menu).getByRole("menuitem", { name: /^Move down/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("the menu also opens the row and detaches it", () => {
    setup();
    fireEvent.contextMenu(row("s2"));
    const menu = screen.getByRole("menu");
    expect(within(menu).getByRole("menuitem", { name: /^Open/ })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: /^Detach from HUL-1/ })).toBeTruthy();
  });

  describe("dragging a row", () => {
    const MIME = "application/x-hulahoop-sub-task";
    // jsdom has no DragEvent, so Testing Library falls back to a plain Event
    // and drops `clientY`; a MouseEvent keeps it.
    beforeAll(() => {
      if (!("DragEvent" in window)) Object.assign(window, { DragEvent: class extends MouseEvent {} });
    });
    /** jsdom has no DataTransfer; this one keeps what the drag start sets. */
    const transfer = () => {
      const data = new Map<string, string>();
      return {
        get types() {
          return [...data.keys()];
        },
        setData: (type: string, value: string) => void data.set(type, value),
        getData: (type: string) => data.get(type) ?? "",
        effectAllowed: "all",
        dropEffect: "none",
      };
    };
    /** Gives the row a box 20px high, so a pointer at y 5 is above its middle and y 15 below. */
    const boxed = (element: HTMLElement) => {
      element.getBoundingClientRect = () => ({ top: 0, bottom: 20, height: 20, left: 0, right: 200, width: 200, x: 0, y: 0, toJSON: () => ({}) });
      return element;
    };
    const drag = (from: string, onto: string, clientY: number) => {
      const dataTransfer = transfer();
      fireEvent.dragStart(row(from), { dataTransfer });
      const target = boxed(row(onto));
      fireEvent.dragEnter(target, { dataTransfer, clientY });
      fireEvent.dragOver(target, { dataTransfer, clientY });
      fireEvent.drop(target, { dataTransfer, clientY });
      return dataTransfer;
    };

    it("a row is draggable, as a whole", () => {
      setup();
      expect(row("s1").getAttribute("draggable")).toBe("true");
    });

    it("dropping above a row's middle puts the dragged row before it", () => {
      setup();
      const dataTransfer = drag("s3", "s1", 5);
      expect(dataTransfer.types).toContain(MIME);
      expect(subApi.reorderSubTasks).toHaveBeenCalledWith("p", ["s3", "s1", "s2"]);
    });

    it("dropping below a row's middle puts the dragged row after it", () => {
      setup();
      drag("s1", "s2", 15);
      expect(subApi.reorderSubTasks).toHaveBeenCalledWith("p", ["s2", "s1", "s3"]);
    });
  });
});

// Done when 5: detaching shows a toast with Undo, and Undo puts it back where it was.
describe("detaching a sub-task", () => {
  it("detaches on the row's X and says the task is now separate", async () => {
    const { onSaved, onChanged } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Detach HUL-3 from HUL-1" }));
    expect(subApi.detachSubTask).toHaveBeenCalledWith("s2");
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith("HUL-3 is now a separate task", expect.any(Function)));
    expect(onChanged).toHaveBeenCalled();
  });

  it("detaches from the right-click menu too", async () => {
    setup();
    fireEvent.contextMenu(row("s2"));
    await userEvent.click(screen.getByRole("menuitem", { name: /^Detach from HUL-1/ }));
    expect(subApi.detachSubTask).toHaveBeenCalledWith("s2");
  });

  it("Undo links it back and restores the order it had", async () => {
    const { onSaved } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Detach HUL-3 from HUL-1" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
    await act(async () => {
      await lastUndo(onSaved)();
    });
    expect(subApi.linkSubTask).toHaveBeenCalledWith("p", "s2");
    expect(subApi.reorderSubTasks).toHaveBeenCalledWith("p", ["s1", "s2", "s3"]);
    expect(subApi.linkSubTask.mock.invocationCallOrder[0]).toBeLessThan(subApi.reorderSubTasks.mock.invocationCallOrder[0]);
  });
});

describe("the add-or-link field", () => {
  it("is the field the board focuses, and is labelled for what it does", () => {
    setup();
    const input = field();
    expect(input.hasAttribute("data-sub-task-add")).toBe(true);
    expect(input.getAttribute("placeholder")).toBe("Add or link a sub-task");
    expect(input.getAttribute("aria-label")).toBe("Add a new sub-task, or link an existing task by ID or title");
  });

  it("offers Create first, then matching open tasks", async () => {
    setup(parentIssue(), [summary({ id: "x", key: "HUL-20", title: "Write the login copy" })]);
    await userEvent.type(field(), "login");
    const options = screen.getAllByRole("option");
    expect(options[0].textContent).toContain("Create “login”");
    expect(options[1].textContent).toContain("HUL-20");
  });

  // Done when 3: a title alone makes a sub-task; the panel stays on the parent, field focused.
  it("creates a sub-task from a title, clears the field and keeps it focused", async () => {
    const { onSaved, onChanged, onOpen } = setup();
    await userEvent.type(field(), "Write the docs{Enter}");
    expect(subApi.createSubTask).toHaveBeenCalledWith("p", "Write the docs");
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith("Added HUL-9 to HUL-1", expect.any(Function)));
    expect(onChanged).toHaveBeenCalled();
    expect(onOpen).not.toHaveBeenCalled();
    expect(field().value).toBe("");
    expect(document.activeElement).toBe(field());
  });

  it("Undo of a created sub-task takes it out again", async () => {
    const { onSaved } = setup();
    await userEvent.type(field(), "Write the docs{Enter}");
    await waitFor(() => expect(onSaved).toHaveBeenCalled());
    await act(async () => {
      await lastUndo(onSaved)();
    });
    expect(subApi.undoCreatedSubTask).toHaveBeenCalledWith("new");
  });

  it("keeps the text and reports the server's refusal", async () => {
    subApi.createSubTask.mockRejectedValue(new Error("HUL-1 has a pull request."));
    const { onError, onSaved } = setup();
    await userEvent.type(field(), "Write the docs{Enter}");
    await waitFor(() => expect(onError).toHaveBeenCalledWith("HUL-1 has a pull request."));
    expect(onSaved).not.toHaveBeenCalled();
    expect(field().value).toBe("Write the docs");
  });

  it("links a free task and says so, and Undo detaches it again", async () => {
    const { onSaved } = setup(parentIssue(), [summary({ id: "x", key: "HUL-20", title: "Loose end" })]);
    await userEvent.type(field(), "HUL-20{Enter}");
    expect(subApi.linkSubTask).toHaveBeenCalledWith("p", "x");
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith("Linked HUL-20 to HUL-1", expect.any(Function)));
    expect(document.activeElement).toBe(field());
    await act(async () => {
      await lastUndo(onSaved)();
    });
    expect(subApi.detachSubTask).toHaveBeenCalledWith("x");
  });

  // Done when 4: linking a task under another parent moves it, the toast says so, and Undo puts it back.
  it("moves a task from another parent, says so, and Undo puts it back in its old place", async () => {
    const issues = [
      summary({ id: "old", key: "HUL-7", title: "Old parent", subTasks: [sub("y", "HUL-8", "Before it"), sub("x", "HUL-20", "Moving one"), sub("z", "HUL-21", "After it")] }),
      summary({ id: "x", key: "HUL-20", title: "Moving one", parent: { id: "old", key: "HUL-7" } }),
    ];
    subApi.linkSubTask.mockResolvedValue({ issue: { id: "x", key: "HUL-20" }, movedFrom: { id: "old", key: "HUL-7" } });
    const { onSaved } = setup(parentIssue(), issues);
    await userEvent.type(field(), "HUL-20");
    expect(screen.getAllByRole("option").find((option) => option.textContent?.includes("HUL-20"))?.textContent).toContain("in HUL-7");
    await userEvent.keyboard("{Enter}");
    expect(subApi.linkSubTask).toHaveBeenCalledWith("p", "x");
    await waitFor(() => expect(onSaved).toHaveBeenCalledWith("Linked HUL-20 to HUL-1, moved from HUL-7", expect.any(Function)));
    subApi.linkSubTask.mockClear();
    await act(async () => {
      await lastUndo(onSaved)();
    });
    expect(subApi.linkSubTask).toHaveBeenCalledWith("old", "x");
    expect(subApi.reorderSubTasks).toHaveBeenCalledWith("old", ["y", "x", "z"]);
  });

  // Done when 6: a task that already has sub-tasks cannot be picked.
  it("greys out a task with sub-tasks, and neither Enter nor a click picks it", async () => {
    setup(parentIssue(), [summary({ id: "q", key: "HUL-30", title: "Has children", subTasks: [sub("k", "HUL-31", "Child")] })]);
    await userEvent.type(field(), "HUL-30");
    const option = screen.getAllByRole("option").find((each) => each.textContent?.includes("HUL-30"))!;
    expect(option.getAttribute("aria-disabled")).toBe("true");
    expect(option.textContent).toContain("has sub-tasks");
    await userEvent.keyboard("{Enter}");
    fireEvent.mouseDown(option);
    fireEvent.click(option);
    expect(subApi.linkSubTask).not.toHaveBeenCalled();
    expect(subApi.createSubTask).not.toHaveBeenCalled();
  });

  it("arrow keys skip a greyed-out task", async () => {
    setup(parentIssue(), [
      summary({ id: "q", key: "HUL-30", title: "match one", subTasks: [sub("k", "HUL-31", "Child")] }),
      summary({ id: "r", key: "HUL-32", title: "match two" }),
    ]);
    await userEvent.type(field(), "match");
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(subApi.linkSubTask).toHaveBeenCalledWith("p", "r");
    expect(subApi.createSubTask).not.toHaveBeenCalled();
  });

  it("picks a row on mousedown without taking focus from the field", async () => {
    setup(parentIssue(), [summary({ id: "x", key: "HUL-20", title: "Loose end" })]);
    await userEvent.type(field(), "loose");
    const option = screen.getAllByRole("option").find((each) => each.textContent?.includes("HUL-20"))!;
    fireEvent.mouseDown(option);
    await waitFor(() => expect(subApi.linkSubTask).toHaveBeenCalledWith("p", "x"));
    expect(document.activeElement).toBe(field());
  });

  it("Escape clears the text and keeps the key from closing the panel", async () => {
    setup();
    let prevented: boolean | null = null;
    const watch = (event: KeyboardEvent) => {
      if (event.key === "Escape") prevented = event.defaultPrevented;
    };
    window.addEventListener("keydown", watch);
    try {
      await userEvent.type(field(), "half a title");
      await userEvent.keyboard("{Escape}");
    } finally {
      window.removeEventListener("keydown", watch);
    }
    expect(field().value).toBe("");
    expect(prevented).toBe(true);
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });
});

// Done when 1-3 of the panel fix: a long title gives way, the key and the row's
// end stay whole, and the add field is the text input the stylesheet pads.
describe("a sub-task row with a long title", () => {
  const long = "A".repeat(300);

  it("keeps its key whole and cuts only the title, with the status and Detach still in the row", () => {
    setup(parentIssue([sub("s1", "HUL-134", long)]));
    const key = row("s1").querySelector(".sub-key") as HTMLElement;
    expect(key).not.toBeNull();
    expect(key.textContent).toBe("HUL-134");
    const title = Array.from(row("s1").querySelectorAll<HTMLElement>(".truncate")).find((node) => node.textContent === long);
    expect(title?.classList.contains("ss-fill")).toBe(true);
    expect(row("s1").querySelector(".sub-status")?.textContent).toBe("To do");
    expect(within(row("s1")).getByRole("button", { name: "Detach HUL-134 from HUL-1" })).toBeTruthy();
  });

  it("keeps a suggested task's key whole too", async () => {
    setup(parentIssue(), [summary({ id: "x", key: "HUL-134", title: "Write the login copy" })]);
    await userEvent.type(field(), "login");
    const option = screen.getAllByRole("option").find((node) => node.textContent?.includes("HUL-134"))!;
    expect(option.querySelector(".sub-key")?.textContent).toBe("HUL-134");
  });

  it("the add field is a text input inside `.sub-add`, so the padded rule reaches it", () => {
    setup();
    const input = document.querySelector('.sub-add > input[type="text"][data-sub-task-add]') as HTMLInputElement;
    expect(input).not.toBeNull();
    expect(input.placeholder).toBe("Add or link a sub-task");
  });
});

// Plan "A parent's status follows its sub-tasks", Done when 2: the panel
// carries the same marker as the card when a sub-task is blocked.
describe("the Sub-tasks section marks a blocked sub-task", () => {
  it("names the blocked sub-task beside the heading", () => {
    setup(parentIssue([sub("s1", "HUL-2", "First step", "in_progress"), sub("s2", "HUL-3", "Second step", "blocked")]));
    const marker = document.querySelector<HTMLElement>(".sub-blocked");
    expect(marker?.textContent).toBe("Blocked: HUL-3");
  });

  it("has no marker when no sub-task is blocked", () => {
    setup();
    expect(document.querySelector(".sub-blocked")).toBeNull();
  });
});
