/**
 * HUL-38: the app loads open proposals apart from the task list, and reloads
 * them when the server announces a `task_proposals` change, so the Inbox and
 * its count follow without a reload.
 */
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ gql: vi.fn() }));
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));

import { announce, type WorkspaceChange } from "./changes";
import { acceptProposals, dismissProposals, loadProposals, useProposals, type TaskProposal } from "./proposals";

const proposal = (id: string): TaskProposal => ({
  id,
  title: `Proposal ${id}`,
  body: "What to do.",
  reason: "Seen while reviewing.",
  state: "open",
  createdAt: "2026-12-01T09:00:00Z",
  projectId: null,
  proposedBy: "Reviewer",
  fromTask: { id: "t1", key: "HUL-1", title: "Task 1" },
  task: null,
});

const change = (over: Partial<WorkspaceChange> = {}): WorkspaceChange => ({
  tables: [],
  issueIds: [],
  runIds: [],
  reloadAll: false,
  ...over,
});

/** Answers `taskProposals` with `list`, per workspace when a map is given. */
function serve(list: TaskProposal[] | Record<string, TaskProposal[]>) {
  api.gql.mockImplementation(async (query: string, variables?: Record<string, unknown>) => {
    if (!query.includes("taskProposals")) return {};
    const found = Array.isArray(list) ? list : list[String(variables?.workspaceId)] ?? [];
    return { taskProposals: found };
  });
}

const loads = () => api.gql.mock.calls.filter(([query]) => String(query).includes("taskProposals")).length;

beforeEach(() => {
  api.gql.mockReset();
});

describe("the proposal calls", () => {
  it("loads a workspace's open proposals", async () => {
    serve([proposal("p1")]);
    expect(await loadProposals("w1")).toEqual([proposal("p1")]);
    const [query, variables] = api.gql.mock.calls[0];
    expect(query).toContain("taskProposals");
    expect(variables).toEqual(expect.objectContaining({ workspaceId: "w1" }));
  });

  it("accepts several in one call, with the chosen priority", async () => {
    const outcomes = [
      { id: "p1", state: "accepted", error: null, task: { id: "t7", key: "HUL-7", title: "One" } },
      { id: "p2", state: "accepted", error: null, task: { id: "t8", key: "HUL-8", title: "Two" } },
    ];
    api.gql.mockResolvedValue({ acceptProposals: outcomes });
    expect(await acceptProposals(["p1", "p2"], "medium")).toEqual(outcomes);
    expect(api.gql).toHaveBeenCalledTimes(1);
    const [query, variables] = api.gql.mock.calls[0];
    expect(query).toContain("acceptProposals");
    expect(variables).toEqual(expect.objectContaining({ ids: ["p1", "p2"], priority: "medium" }));
  });

  it("dismisses several in one call", async () => {
    const outcomes = [
      { id: "p1", state: "dismissed", error: null, task: null },
      { id: "p2", state: "dismissed", error: null, task: null },
    ];
    api.gql.mockResolvedValue({ dismissProposals: outcomes });
    expect(await dismissProposals(["p1", "p2"])).toEqual(outcomes);
    expect(api.gql).toHaveBeenCalledTimes(1);
    const [query, variables] = api.gql.mock.calls[0];
    expect(query).toContain("dismissProposals");
    expect(variables).toEqual(expect.objectContaining({ ids: ["p1", "p2"] }));
  });
});

describe("useProposals", () => {
  it("loads the workspace's proposals", async () => {
    serve([proposal("p1"), proposal("p2")]);
    const { result } = renderHook(() => useProposals("w1"));
    await waitFor(() => expect(result.current.proposals.map((p) => p.id)).toEqual(["p1", "p2"]));
  });

  it("loads nothing without a workspace", async () => {
    serve([proposal("p1")]);
    const { result } = renderHook(() => useProposals(null));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(result.current.proposals).toEqual([]);
    expect(loads()).toBe(0);
  });

  it("reloads on a task_proposals change and on reloadAll, not on an issues change", async () => {
    serve([proposal("p1")]);
    const { result } = renderHook(() => useProposals("w1"));
    await waitFor(() => expect(result.current.proposals).toHaveLength(1));
    const before = loads();

    await act(async () => announce(change({ tables: ["issues"] })));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(loads()).toBe(before);

    serve([proposal("p1"), proposal("p2")]);
    await act(async () => announce(change({ tables: ["task_proposals"] })));
    await waitFor(() => expect(result.current.proposals).toHaveLength(2));

    serve([]);
    await act(async () => announce(change({ reloadAll: true })));
    await waitFor(() => expect(result.current.proposals).toHaveLength(0));
  });

  it("clears at once when the workspace changes, then loads the new one", async () => {
    serve({ w1: [proposal("p1")], w2: [proposal("p9")] });
    const { result, rerender } = renderHook(({ workspace }) => useProposals(workspace), {
      initialProps: { workspace: "w1" as string | null },
    });
    await waitFor(() => expect(result.current.proposals.map((p) => p.id)).toEqual(["p1"]));

    let release: () => void = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    api.gql.mockImplementation(async (query: string) => {
      await held;
      return query.includes("taskProposals") ? { taskProposals: [proposal("p9")] } : {};
    });
    rerender({ workspace: "w2" });
    expect(result.current.proposals).toEqual([]);
    release();
    await waitFor(() => expect(result.current.proposals.map((p) => p.id)).toEqual(["p9"]));
  });

  it("keeps the last list when a load fails, and throws nothing", async () => {
    serve([proposal("p1")]);
    const { result } = renderHook(() => useProposals("w1"));
    await waitFor(() => expect(result.current.proposals).toHaveLength(1));

    api.gql.mockRejectedValue(new Error("server unreachable"));
    await act(async () => {
      await result.current.reload();
    });
    expect(result.current.proposals.map((p) => p.id)).toEqual(["p1"]);
  });

  it("reload loads the list again", async () => {
    serve([proposal("p1")]);
    const { result } = renderHook(() => useProposals("w1"));
    await waitFor(() => expect(result.current.proposals).toHaveLength(1));
    serve([]);
    await act(async () => {
      await result.current.reload();
    });
    expect(result.current.proposals).toEqual([]);
  });
});
