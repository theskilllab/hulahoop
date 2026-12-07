import { renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "./api";

const { loadBoard } = vi.hoisted(() => ({ loadBoard: vi.fn() }));
vi.mock("./api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./api")>()),
  loadBoard,
}));

import { useBoardTasks } from "./boardTasks";
import type { SubTaskMode } from "./subTasks";

// Contract (plan HUL-121, `boardTasks.ts`): in Parents, with a sub-task known,
// the board draws the server's top-level answer; otherwise the flat list and no
// request at all.

const task = (key: string, over: Partial<IssueSummary> = {}): IssueSummary =>
  ({ id: key, key, title: key, status: "todo", priority: "medium", projectId: null, labels: [], ...over }) as unknown as IssueSummary;

const parent = task("HUL-1", { subTasks: [{ id: "HUL-2", key: "HUL-2", title: "HUL-2", status: "todo", assignee: null, currentRun: null }] });
const child = task("HUL-2", { parent: { id: "HUL-1", key: "HUL-1" } });
const withSubs = () => [parent, child, task("HUL-3")];

type Args = { workspaceId: string; flat: IssueSummary[]; showDone: boolean; mode: SubTaskMode };
const hook = (initial: Args) =>
  renderHook((args: Args) => useBoardTasks(args.workspaceId, args.flat, args.showDone, args.mode), { initialProps: initial });

describe("useBoardTasks", () => {
  it("in Flat returns the flat list and sends nothing", () => {
    const flat = withSubs();
    const { result } = hook({ workspaceId: "w1", flat, showDone: false, mode: "flat" });
    expect(result.current.issues).toBe(flat);
    expect(result.current.hasSubTasks).toBe(true);
    expect(loadBoard).not.toHaveBeenCalled();
  });

  it("without a sub-task returns the flat list and sends nothing, even in Parents", () => {
    const flat = [task("HUL-1"), task("HUL-3")];
    const { result } = hook({ workspaceId: "w1", flat, showDone: false, mode: "parents" });
    expect(result.current.issues).toBe(flat);
    expect(result.current.hasSubTasks).toBe(false);
    expect(loadBoard).not.toHaveBeenCalled();
  });

  it("in Parents asks for top-level tasks and returns exactly the answer", async () => {
    const answer = [parent, task("HUL-3")];
    loadBoard.mockResolvedValue(answer);
    const { result } = hook({ workspaceId: "w1", flat: withSubs(), showDone: true, mode: "parents" });
    expect(result.current.issues).toBeNull();
    await waitFor(() => expect(result.current.issues).toBe(answer));
    expect(loadBoard).toHaveBeenCalledWith("w1", true, true);
  });

  it("reloads when the flat list changes and keeps the previous answer meanwhile", async () => {
    const first = [parent];
    const second = [parent, task("HUL-3")];
    loadBoard.mockResolvedValueOnce(first);
    const { result, rerender } = hook({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    await waitFor(() => expect(result.current.issues).toBe(first));

    let release: (value: IssueSummary[]) => void = () => {};
    loadBoard.mockReturnValueOnce(new Promise<IssueSummary[]>((resolve) => (release = resolve)));
    rerender({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    expect(loadBoard).toHaveBeenCalledTimes(2);
    expect(result.current.issues).toBe(first);
    release(second);
    await waitFor(() => expect(result.current.issues).toBe(second));
  });

  it("drops an answer that is not the newest", async () => {
    let releaseOld: (value: IssueSummary[]) => void = () => {};
    const old = [task("OLD-1")];
    const fresh = [parent];
    loadBoard.mockReturnValueOnce(new Promise<IssueSummary[]>((resolve) => (releaseOld = resolve)));
    loadBoard.mockResolvedValueOnce(fresh);
    const { result, rerender } = hook({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    rerender({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    await waitFor(() => expect(result.current.issues).toBe(fresh));
    releaseOld(old);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(result.current.issues).toBe(fresh);
  });

  it("keeps the previous answer when a reload fails", async () => {
    const first = [parent];
    loadBoard.mockResolvedValueOnce(first);
    const { result, rerender } = hook({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    await waitFor(() => expect(result.current.issues).toBe(first));
    loadBoard.mockRejectedValueOnce(new Error("offline"));
    rerender({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(result.current.issues).toBe(first);
  });

  it("forgets the answer of another workspace", async () => {
    loadBoard.mockResolvedValueOnce([parent]);
    const { result, rerender } = hook({ workspaceId: "w1", flat: withSubs(), showDone: false, mode: "parents" });
    await waitFor(() => expect(result.current.issues).not.toBeNull());
    loadBoard.mockReturnValueOnce(new Promise(() => {}));
    rerender({ workspaceId: "w2", flat: withSubs(), showDone: false, mode: "parents" });
    expect(result.current.issues).toBeNull();
    expect(loadBoard).toHaveBeenLastCalledWith("w2", false, true);
  });
});
