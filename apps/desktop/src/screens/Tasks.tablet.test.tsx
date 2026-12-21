/**
 * Tasks at 820 on a tablet (iPad plan D10): nothing is open until a task is
 * picked; an opened task sits docked beside the board, whatever was stored
 * on the Mac, with only a close button; closing it removes the panel.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IssueSummary } from "../api";

vi.mock("../api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api")>()),
  gql: vi.fn().mockResolvedValue({}),
  loadIssueDetail: vi.fn().mockReturnValue(new Promise(() => {})),
}));

import { atTablet, leaveTablet } from "../test/tablet";
import Tasks from "./Tasks";

const issue = (key: string): IssueSummary =>
  ({ id: key, key, title: `Title ${key}`, status: "todo", priority: "medium", projectId: null, labels: [] }) as unknown as IssueSummary;

function Harness({ start, onOpen }: { start: string | null; onOpen: (id: string | null) => void }) {
  const [openId, setOpenId] = useState<string | null>(start);
  return (
    <Tasks
      workspaceId="w1"
      issues={[issue("HUL-1"), issue("HUL-2")]}
      projects={[]}
      agents={[]}
      milestones={[]}
      artifacts={[]}
      onOpenArtifact={() => {}}
      onOpenAgent={() => {}}
      projectFilter={[]}
      onProjectFilter={() => {}}
      showDone={false}
      onShowDone={() => {}}
      doneCount={0}
      openId={openId}
      onOpen={(id) => {
        onOpen(id);
        setOpenId(id);
      }}
      onNew={() => {}}
      onChanged={() => {}}
    />
  );
}

const panel = () => screen.queryByRole("dialog", { name: "Task HUL-1" });

beforeEach(async () => {
  localStorage.clear();
  await atTablet();
});
afterEach(() => leaveTablet());

describe("Tasks on a tablet", () => {
  it("opens no task by itself", () => {
    render(<Harness start={null} onOpen={vi.fn()} />);
    expect(screen.getByRole("list", { name: "Board" })).toBeTruthy();
    expect(document.querySelector(".side-panel")).toBeNull();
  });

  it.each([
    ["nothing stored", null],
    ["floating stored", "floating"],
  ])("docks an opened task beside the board with %s", (_, stored) => {
    if (stored) localStorage.setItem("hulahoop.tasks.panel", stored);
    render(<Harness start="HUL-1" onOpen={vi.fn()} />);
    expect(panel()?.className).toBe("side-panel docked");
    expect(panel()?.parentElement?.classList.contains("tasks-work")).toBe(true);
    expect(screen.getByRole("list", { name: "Board" })).toBeTruthy();
  });

  it("has only a close button among the window buttons", () => {
    render(<Harness start="HUL-1" onOpen={vi.fn()} />);
    expect(screen.getByRole("button", { name: "Close (Esc)" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Dock the panel|Float the panel/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Maximize panel|Restore panel size/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  it("removes the panel when it is closed", async () => {
    const onOpen = vi.fn();
    render(<Harness start="HUL-1" onOpen={onOpen} />);
    await userEvent.click(screen.getByRole("button", { name: "Close (Esc)" }));
    expect(onOpen).toHaveBeenCalledWith(null);
    expect(document.querySelector(".side-panel")).toBeNull();
    expect(screen.getByRole("list", { name: "Board" })).toBeTruthy();
  });
});
