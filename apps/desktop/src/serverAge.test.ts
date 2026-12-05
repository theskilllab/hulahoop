import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  clearOutdated,
  outdatedMessage,
  reportOutdated,
  unknownToServer,
  useOutdated,
  useOutdatedScreens,
} from "./serverAge";

afterEach(() => {
  act(() => clearOutdated());
});

describe("unknownToServer", () => {
  it.each([
    'Unknown field "seedDescription" on type "Repository".',
    'Unknown field "seedDescription" on type "Repository". Did you mean "description"?',
    'Unknown argument "issueId" on field "approveCriteria" of type "MutationRoot".',
    'Unknown type "NewThing"',
    'Invalid value for argument "input", unknown field "colour" of type "ProjectInput"',
  ])("takes %j as the server not knowing what the app asked for", (message) => {
    expect(unknownToServer([message])).toBe(true);
  });

  it("counts a request when any one of its messages matches", () => {
    expect(
      unknownToServer(["not found", 'Unknown field "x" on type "Issue".']),
    ).toBe(true);
  });

  it.each([
    "not found",
    'Unknown directive "x"',
    'Unknown fragment: "x"',
    'the task has an unknown field "x" in its plan',
  ])("does not take %j for an old server", (message) => {
    expect(unknownToServer([message])).toBe(false);
  });

  it("is false for no messages", () => {
    expect(unknownToServer([])).toBe(false);
  });
});

describe("outdatedMessage", () => {
  const save = "Could not save: this server is older than the app needs.";
  const load = "Could not load: this server is older than the app needs.";

  it("speaks of saving for a mutation, leading whitespace or not", () => {
    expect(outdatedMessage("mutation ($id: UUID!) { approve(id: $id) }")).toBe(
      save,
    );
    expect(
      outdatedMessage("\n  mutation ($id: UUID!) { approve(id: $id) }"),
    ).toBe(save);
  });

  it("speaks of loading for a query, named or bare", () => {
    expect(outdatedMessage("query { issues { id } }")).toBe(load);
    expect(outdatedMessage("{ issues { id } }")).toBe(load);
  });
});

describe("the outdated flag", () => {
  it("starts down", () => {
    const { result } = renderHook(() => useOutdated());
    expect(result.current).toBe(false);
  });

  it("re-renders once however many times it is raised, and comes down when cleared", () => {
    let renders = 0;
    const { result } = renderHook(() => {
      renders += 1;
      return useOutdated();
    });
    const before = renders;
    act(() => {
      reportOutdated();
    });
    act(() => {
      reportOutdated();
      reportOutdated();
    });
    expect(result.current).toBe(true);
    expect(renders - before).toBe(1);

    act(() => clearOutdated());
    expect(result.current).toBe(false);
  });
});

describe("the screens a missing field affects", () => {
  it("are none to start with", () => {
    const { result } = renderHook(() => useOutdatedScreens());
    expect(result.current).toEqual([]);
  });

  it("are stored with the flag, and a report without screens keeps them", () => {
    const flag = renderHook(() => useOutdated());
    const screens = renderHook(() => useOutdatedScreens());
    act(() => reportOutdated(["Agents", "Tasks"]));
    expect(flag.result.current).toBe(true);
    expect(screens.result.current).toEqual(["Agents", "Tasks"]);

    act(() => reportOutdated());
    expect(screens.result.current).toEqual(["Agents", "Tasks"]);
  });

  it("are replaced by a later report, even while the flag is already up", () => {
    const screens = renderHook(() => useOutdatedScreens());
    act(() => reportOutdated());
    expect(screens.result.current).toEqual([]);
    act(() => reportOutdated(["Cost"]));
    expect(screens.result.current).toEqual(["Cost"]);
    act(() => reportOutdated(["Inbox", "Tasks"]));
    expect(screens.result.current).toEqual(["Inbox", "Tasks"]);
  });

  it("are emptied when the flag is cleared", () => {
    const screens = renderHook(() => useOutdatedScreens());
    act(() => reportOutdated(["Tasks"]));
    act(() => clearOutdated());
    expect(screens.result.current).toEqual([]);
  });

  it("keep the same array between renders while nothing changed", () => {
    const { result, rerender } = renderHook(() => useOutdatedScreens());
    act(() => reportOutdated(["Tasks"]));
    const first = result.current;
    rerender();
    act(() => reportOutdated());
    expect(result.current).toBe(first);
  });
});
