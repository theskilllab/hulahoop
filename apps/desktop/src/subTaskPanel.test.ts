import { describe, expect, it } from "vitest";
import type { IssueSummary, SubTaskSummary } from "./api";
import { moveTo, parentMoveLabel, parentMoved, suggestions } from "./subTaskPanel";

const task = (over: Partial<IssueSummary> & { id: string; key: string }): IssueSummary =>
  ({
    title: `Task ${over.key}`,
    status: "todo",
    projectId: "p1",
    parent: null,
    subTasks: [],
    ...over,
  }) as unknown as IssueSummary;

const sub = (id: string, status = "todo") => ({ id, key: id, title: id, status }) as unknown as SubTaskSummary;

const parent = { id: "parent", projectId: "p1" };

const links = (list: ReturnType<typeof suggestions>) =>
  list.flatMap((suggestion) => (suggestion.kind === "link" ? [suggestion] : []));

describe("suggestions for the add-or-link field", () => {
  it("offers nothing for an empty or blank query", () => {
    expect(suggestions("", parent, [task({ id: "a", key: "HUL-1" })])).toEqual([]);
    expect(suggestions("   ", parent, [task({ id: "a", key: "HUL-1" })])).toEqual([]);
  });

  it("offers Create with the trimmed title first", () => {
    const list = suggestions("  Login page  ", parent, [task({ id: "a", key: "HUL-1", title: "Login page copy" })]);
    expect(list[0]).toEqual({ kind: "new", title: "Login page" });
    expect(links(list).map((s) => s.task.id)).toEqual(["a"]);
  });

  it("matches by key or by title, whatever the case", () => {
    const issues = [
      task({ id: "a", key: "HUL-12", title: "Something" }),
      task({ id: "b", key: "HUL-40", title: "Fix the LOGIN form" }),
      task({ id: "c", key: "HUL-41", title: "Unrelated" }),
    ];
    expect(links(suggestions("hul-12", parent, issues)).map((s) => s.task.id)).toEqual(["a"]);
    expect(links(suggestions("login", parent, issues)).map((s) => s.task.id)).toEqual(["b"]);
  });

  it("leaves Create out when a candidate's key is the query", () => {
    const list = suggestions("hul-12", parent, [task({ id: "a", key: "HUL-12" })]);
    expect(list.some((s) => s.kind === "new")).toBe(false);
    expect(links(list)).toHaveLength(1);
  });

  it("keeps at most six candidates, the parent's project first, in a stable order", () => {
    const issues = [
      task({ id: "o1", key: "OTH-1", title: "match", projectId: "p2" }),
      task({ id: "o2", key: "OTH-2", title: "match", projectId: "p2" }),
      task({ id: "h1", key: "HUL-1", title: "match" }),
      task({ id: "o3", key: "OTH-3", title: "match", projectId: null }),
      task({ id: "h2", key: "HUL-2", title: "match" }),
      task({ id: "o4", key: "OTH-4", title: "match", projectId: "p2" }),
      task({ id: "o5", key: "OTH-5", title: "match", projectId: "p2" }),
      task({ id: "h3", key: "HUL-3", title: "match" }),
    ];
    const list = suggestions("match", parent, issues);
    expect(list[0]).toEqual({ kind: "new", title: "match" });
    expect(links(list).map((s) => s.task.id)).toEqual(["h1", "h2", "h3", "o1", "o2", "o3"]);
  });

  it("leaves out done and cancelled tasks, the parent itself and its own sub-tasks", () => {
    const issues = [
      task({ id: "parent", key: "HUL-1", title: "match" }),
      task({ id: "done", key: "HUL-2", title: "match", status: "done" }),
      task({ id: "gone", key: "HUL-3", title: "match", status: "cancelled" }),
      task({ id: "mine", key: "HUL-4", title: "match", parent: { id: "parent", key: "HUL-1" } }),
      task({ id: "open", key: "HUL-5", title: "match", status: "in_review" }),
    ];
    expect(links(suggestions("match", parent, issues)).map((s) => s.task.id)).toEqual(["open"]);
  });

  it("greys out a task with sub-tasks of its own and tags it", () => {
    const [only] = links(suggestions("match", parent, [task({ id: "a", key: "HUL-9", title: "match", subTasks: [sub("x")] })]));
    expect(only.off).toBe(true);
    expect(only.tag).toBe("has sub-tasks");
  });

  it("tags a task under another parent with that parent's key, and leaves it pickable", () => {
    const [only] = links(suggestions("match", parent, [task({ id: "a", key: "HUL-9", title: "match", parent: { id: "other", key: "HUL-7" } })]));
    expect(only.off).toBe(false);
    expect(only.tag).toBe("in HUL-7");
  });

  it("gives a free top-level task no tag", () => {
    const [only] = links(suggestions("match", parent, [task({ id: "a", key: "HUL-9", title: "match" })]));
    expect(only.off).toBe(false);
    expect(only.tag).toBeNull();
  });
});

describe("moveTo", () => {
  const ids = ["a", "b", "c", "d"];

  it("moves an id to the given place", () => {
    expect(moveTo(ids, "c", 0)).toEqual(["c", "a", "b", "d"]);
    expect(moveTo(ids, "a", 2)).toEqual(["b", "c", "a", "d"]);
    expect(moveTo(ids, "b", 3)).toEqual(["a", "c", "d", "b"]);
  });

  it("clamps the place to the list", () => {
    expect(moveTo(ids, "c", -4)).toEqual(["c", "a", "b", "d"]);
    expect(moveTo(ids, "b", 99)).toEqual(["a", "c", "d", "b"]);
  });

  it("does not change the list it was given", () => {
    const before = [...ids];
    moveTo(ids, "a", 3);
    expect(ids).toEqual(before);
  });
});

describe("parentMoved", () => {
  const titles: Record<string, string> = { todo: "To do", backlog: "Backlog", in_progress: "In progress" };
  const title = (status: string) => titles[status] ?? status;

  it("says the sub-tasks moved when the parent reached the status asked for", () => {
    expect(parentMoved("HUL-1", "todo", "todo", title)).toBe("HUL-1: sub-tasks moved to To do");
  });

  it("says where the parent stays when started sub-tasks kept it there", () => {
    expect(parentMoved("HUL-1", "backlog", "in_progress", title)).toBe(
      "HUL-1 stays In progress: its sub-tasks that have started were left where they are",
    );
  });
});

describe("parentMoveLabel", () => {
  it("names what a parent's two moves do to its sub-tasks", () => {
    expect(parentMoveLabel("todo")).toBe("Move sub-tasks to To do");
    expect(parentMoveLabel("backlog")).toBe("Return unstarted sub-tasks to Backlog");
  });

  it("has nothing for a move a parent does not have", () => {
    expect(parentMoveLabel("in_progress")).toBeNull();
  });
});
