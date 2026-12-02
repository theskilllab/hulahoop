import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
}));

import Tasks from "./Tasks";

const issue = (key: string, projectId: string | null): IssueSummary =>
  ({ id: key, key, title: `Title ${key}`, status: "todo", priority: "medium", projectId, labels: [] }) as unknown as IssueSummary;

const issues = [issue("HUL-1", "p1"), issue("HUL-2", null), issue("BAL-3", "p2"), issue("OTH-4", "p3")];
const projects = [
  { id: "p1", name: "Hulahoop", prefix: "HUL" },
  { id: "p2", name: "Balance", prefix: "BAL" },
  { id: "p3", name: "Other", prefix: "OTH" },
] as never[];

function setup(projectFilter: string[], onProjectFilter = vi.fn(), openId: string | null = null) {
  localStorage.setItem("hulahoop.tasks.layout", "list");
  render(
    <Tasks
      workspaceId="w1"
      issues={issues}
      projects={projects}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onNewArtifact={() => {}}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={projectFilter}
      onProjectFilter={onProjectFilter}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={openId}
      onOpen={() => {}}
      onNew={() => {}}
      onChanged={() => {}}
    />,
  );
  return onProjectFilter;
}

beforeEach(() => localStorage.clear());

const shown = () => ["HUL-1", "HUL-2", "BAL-3", "OTH-4"].filter((key) => screen.queryByText(`Title ${key}`));

describe("Tasks project filter", () => {
  it("has no native select and opens a multi-select popover with All projects checked", async () => {
    setup([]);
    expect(document.querySelector("select")).toBeNull();
    const trigger = screen.getByRole("button", { name: "Project" });
    expect(trigger.textContent).toContain("All projects");
    await userEvent.click(trigger);
    expect(document.querySelector(".sel-pop")).not.toBeNull();
    expect(screen.getByRole("listbox", { name: "Project" }).getAttribute("aria-multiselectable")).toBe("true");
    expect(screen.getByRole("textbox", { name: "Search Project" })).toBeTruthy();
    expect(screen.getByRole("option", { name: /No project/ })).toBeTruthy();
    expect(screen.getByRole("option", { name: /All projects/ }).getAttribute("aria-selected")).toBe("true");
  });

  it("shows every task for an empty filter", () => {
    setup([]);
    expect(shown()).toEqual(["HUL-1", "HUL-2", "BAL-3", "OTH-4"]);
  });

  it("shows only tasks without a project for No project", () => {
    setup(["none"]);
    expect(shown()).toEqual(["HUL-2"]);
  });

  it("shows the tasks of both chosen projects", () => {
    setup(["p1", "p2"]);
    expect(shown()).toEqual(["HUL-1", "BAL-3"]);
    expect(screen.getByRole("button", { name: "Project" }).textContent).toContain("2 projects");
  });

  it("adding No project also shows unfiled tasks", () => {
    setup(["p1", "p2", "none"]);
    expect(shown()).toEqual(["HUL-1", "HUL-2", "BAL-3"]);
  });

  it("names a single chosen project on the trigger", () => {
    setup(["p2"]);
    expect(screen.getByRole("button", { name: "Project" }).textContent).toContain("BAL · Balance");
  });

  it("adds a project to the filter and keeps the popover open", async () => {
    const onProjectFilter = setup(["p1"]);
    await userEvent.click(screen.getByRole("button", { name: "Project" }));
    await userEvent.click(screen.getByRole("option", { name: /BAL · Balance/ }));
    expect(onProjectFilter).toHaveBeenLastCalledWith(["p1", "p2"]);
    expect(document.querySelector(".sel-pop")).not.toBeNull();
  });

  it("reports No project as the \"none\" entry", async () => {
    const onProjectFilter = setup([]);
    await userEvent.click(screen.getByRole("button", { name: "Project" }));
    await userEvent.click(screen.getByRole("option", { name: /No project/ }));
    expect(onProjectFilter).toHaveBeenLastCalledWith(["none"]);
  });

  it("All projects clears the filter", async () => {
    const onProjectFilter = setup(["p1", "none"]);
    await userEvent.click(screen.getByRole("button", { name: "Project" }));
    await userEvent.click(screen.getByRole("option", { name: /All projects/ }));
    expect(onProjectFilter).toHaveBeenLastCalledWith([]);
  });
});

describe("Tasks list columns", () => {
  it("shows a Milestone column instead of Due", () => {
    setup([]);
    const head = document.querySelector(".task-list-head") as HTMLElement;
    expect(head.textContent).toContain("Milestone");
    expect(head.textContent).not.toContain("Due");
  });
});

describe("Tasks panel docking", () => {
  const panel = () => screen.getByRole("dialog", { name: "Task HUL-1" });

  it("opens the panel floating when nothing is stored", () => {
    setup([], vi.fn(), "HUL-1");
    expect(panel().classList.contains("docked")).toBe(false);
  });

  it("opens the panel docked when docked is stored", () => {
    localStorage.setItem("hulahoop.tasks.panel", "docked");
    setup([], vi.fn(), "HUL-1");
    expect(panel().classList.contains("docked")).toBe(true);
  });

  it("stores the choice each time the dock button is pressed", async () => {
    setup([], vi.fn(), "HUL-1");
    await userEvent.click(screen.getByRole("button", { name: "Dock the panel beside the page" }));
    expect(localStorage.getItem("hulahoop.tasks.panel")).toBe("docked");
    expect(panel().classList.contains("docked")).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Float the panel over the page" }));
    expect(localStorage.getItem("hulahoop.tasks.panel")).toBe("floating");
    expect(panel().classList.contains("docked")).toBe(false);
  });
});
