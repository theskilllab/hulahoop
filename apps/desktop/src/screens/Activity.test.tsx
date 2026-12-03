import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Agent, IssueSummary, RecentRun } from "../api";

vi.mock("../api", async (importOriginal) => ({ ...(await importOriginal<typeof import("../api")>()), loadRecentRuns: vi.fn() }));

import { Activity } from "./Misc";

// Contract: the Activity screen names its columns in a header row, `.activity-row.head`,
// that shares the rows' grid and sits first in `.activity-table`.

const run = (over: Partial<RecentRun> = {}): RecentRun => ({
  id: "r1",
  issueId: "i1",
  agentId: "a1",
  status: "succeeded",
  adapter: "pi",
  model: "anthropic/claude-sonnet-4",
  attempt: 1,
  tokensIn: 1200,
  tokensOut: 300,
  error: null,
  startedAt: "2026-12-01T10:00:00Z",
  finishedAt: "2026-12-01T10:05:00Z",
  ...over,
});
const issues = [{ id: "i1", key: "HUL-1", title: "A task" }] as unknown as IssueSummary[];
const agents = [{ id: "a1", name: "Builder" }] as unknown as Agent[];

function show(runs: RecentRun[]) {
  return render(<Activity runners={runs} issues={issues} agents={agents} onOpen={() => {}} />);
}

describe("Activity column names", () => {
  it("with runs, names the columns in the rows' order, above the rows", () => {
    const view = show([run()]);
    const head = view.container.querySelector(".activity-table > .activity-row.head") as HTMLElement;
    expect(head).not.toBeNull();
    expect(head.getAttribute("aria-hidden")).toBe("true");
    const names = Array.from(head.children).map((cell) => cell.textContent?.trim());
    expect(names).toEqual(["", "Task", "Agent", "Tokens in / out", "Started", "Status"]);
    const firstRow = view.container.querySelector("button.activity-row") as HTMLElement;
    expect(firstRow.children).toHaveLength(head.children.length);
    expect(head.compareDocumentPosition(firstRow) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(view.container.querySelector(".activity-table")?.firstElementChild).toBe(head);
  });

  it("with no runs, renders no header and still says No runs yet.", () => {
    const view = show([]);
    expect(view.container.querySelector(".activity-row.head")).toBeNull();
    expect(screen.getByText("No runs yet.").closest(".activity-table")).not.toBeNull();
  });

  it("is a filling screen, so its header stays put while the table scrolls", () => {
    const view = show([run()]);
    const section = view.container.querySelector("section.activity") as HTMLElement;
    expect(section.classList.contains("screen")).toBe(true);
    expect(section.classList.contains("fill")).toBe(true);
  });
});
