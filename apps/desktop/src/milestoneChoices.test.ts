import { describe, expect, it } from "vitest";
import type { Milestone } from "./api";
import { milestoneChoices } from "./milestoneChoices";

// Contract: `milestoneChoices(milestones, projectId, currentId)` gives the task's
// Milestone dropdown: "None", the open milestones that fit its project, and the one it has.

const milestone = (id: string, projectId: string | null, status = "open"): Milestone => ({
  id,
  projectId,
  title: `T-${id}`,
  body: "",
  status,
  targetDate: null,
  createdAt: "2026-01-01T00:00:00Z",
});

const list = [
  milestone("open-p1", "p1"),
  milestone("closed-p1", "p1", "closed"),
  milestone("loose", null),
  milestone("closed-loose", null, "closed"),
  milestone("open-p2", "p2"),
];

describe("milestoneChoices", () => {
  it("a task with no milestone has the value of None, listed first", () => {
    const { value, options } = milestoneChoices(list, "p1", null);
    expect(options[0]).toEqual({ value: "", label: "None" });
    expect(value).toBe("");
  });

  it("offers the open milestones of the task's project and of no project, in the order given", () => {
    const { options } = milestoneChoices(list, "p1", null);
    expect(options.map((option) => option.value)).toEqual(["", "open-p1", "loose"]);
    expect(options[1]).toEqual(expect.objectContaining({ value: "open-p1", label: "T-open-p1" }));
  });

  it("a task with no project gets the open milestones of no project", () => {
    const { options } = milestoneChoices(list, null, null);
    expect(options.map((option) => option.value)).toEqual(["", "loose"]);
  });

  it("does not offer a closed milestone, unless it is the task's own, where it shows Completed", () => {
    const { value, options } = milestoneChoices(list, "p1", "closed-p1");
    expect(options.map((option) => option.value)).toEqual(["", "open-p1", "loose", "closed-p1"]);
    expect(options[3]).toEqual(expect.objectContaining({ label: "T-closed-p1", detail: "Completed" }));
    expect(value).toBe("closed-p1");
  });

  it("appends the task's own milestone of another project, without Completed when it is open", () => {
    const { value, options } = milestoneChoices(list, "p1", "open-p2");
    expect(options.map((option) => option.value)).toEqual(["", "open-p1", "loose", "open-p2"]);
    expect(options[3].detail).toBeUndefined();
    expect(value).toBe("open-p2");
  });

  it("a task whose milestone belongs to no project has that milestone as its value, listed once", () => {
    const { value, options } = milestoneChoices(list, "p1", "loose");
    expect(value).toBe("loose");
    expect(options.filter((option) => option.value === "loose")).toHaveLength(1);
  });

  it("a milestone id that is in no loaded milestone falls back to None", () => {
    const { value, options } = milestoneChoices(list, "p1", "gone");
    expect(value).toBe("");
    expect(options.some((option) => option.value === "gone")).toBe(false);
  });
});
