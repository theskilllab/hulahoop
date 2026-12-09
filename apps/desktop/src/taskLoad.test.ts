import { describe, expect, it } from "vitest";
import { READY, taskLoad } from "./taskLoad";

// Contract (plan D5, `taskLoad.ts`): whether the task list on screen belongs to
// the workspace on screen. `listFor` is the workspace whose list has landed.

describe("taskLoad", () => {
  it("is ready once the list of the workspace on screen has landed", () => {
    expect(taskLoad("w1", "w1", null)).toEqual({ state: "ready" });
    expect(READY).toEqual({ state: "ready" });
  });

  it("stays ready when a later refresh fails, so the list stays on screen", () => {
    expect(taskLoad("w1", "w1", "offline")).toEqual({ state: "ready" });
  });

  it("is loading before the first answer", () => {
    expect(taskLoad(null, "w1", null)).toEqual({ state: "loading" });
  });

  it("is failed with the message when the first load failed", () => {
    expect(taskLoad(null, "w1", "server said no")).toEqual({ state: "failed", message: "server said no" });
  });

  it("is loading after a switch to another workspace, not the old workspace's list", () => {
    expect(taskLoad("w1", "w2", null)).toEqual({ state: "loading" });
    expect(taskLoad("w1", "w2", "offline")).toEqual({ state: "failed", message: "offline" });
  });
});
