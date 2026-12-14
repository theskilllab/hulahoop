import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "../api";
import { atPhoneWidth, resetWidth } from "../test/device";
import SubTaskMarker from "./SubTaskMarker";

// Contract (plan HUL-121, Done when 3): the marker shows done/total, one tick
// per sub-task in their order coloured by status, and a signal with its own
// icon and name for a blocked sub-task, one in review and one being worked on.

const sub = (key: string, status: string, over: Partial<SubTaskSummary> = {}): SubTaskSummary =>
  ({ id: `id-${key}`, key, title: `Title ${key}`, status, assignee: null, currentRun: null, ...over }) as SubTaskSummary;

const running = { id: "r1", agentId: "a1", status: "running", waitReason: null } as SubTaskSummary["currentRun"];

const parent = (subTasks: SubTaskSummary[] | undefined): IssueSummary =>
  ({ id: "REL-104", key: "REL-104", title: "Parent", status: "in_progress", priority: "medium", subTasks }) as unknown as IssueSummary;

const mixed = [
  sub("REL-111", "done"),
  sub("REL-112", "in_progress", { currentRun: running }),
  sub("REL-113", "blocked"),
  sub("REL-114", "in_review"),
];

const marker = () => screen.getByRole("button", { name: /sub-tasks? done/ });

describe("SubTaskMarker", () => {
  it("draws nothing for a task without sub-tasks", () => {
    const { container: none } = render(<SubTaskMarker issue={parent([])} onOpen={() => {}} />);
    expect(none.innerHTML).toBe("");
    const { container: missing } = render(<SubTaskMarker issue={parent(undefined)} onOpen={() => {}} />);
    expect(missing.innerHTML).toBe("");
  });

  it("shows done/total and names it", () => {
    render(<SubTaskMarker issue={parent(mixed)} onOpen={() => {}} />);
    expect(marker().textContent).toContain("1/4");
    expect(marker().getAttribute("aria-label")).toBe("1 of 4 sub-tasks done. Show the list");
    expect(marker().getAttribute("aria-haspopup")).toBe("menu");
    expect(marker().tabIndex).toBe(0);
  });

  it("announces a dialog on a phone, where the list opens as a sheet", () => {
    atPhoneWidth();
    try {
      render(<SubTaskMarker issue={parent(mixed)} onOpen={() => {}} />);
      expect(marker().getAttribute("aria-haspopup")).toBe("dialog");
    } finally {
      resetWidth();
    }
  });

  it("says sub-task in the singular", () => {
    render(<SubTaskMarker issue={parent([sub("REL-111", "todo")])} onOpen={() => {}} />);
    expect(marker().getAttribute("aria-label")).toBe("0 of 1 sub-task done. Show the list");
    expect(marker().textContent).toContain("0/1");
  });

  it("draws one tick per sub-task, in their order, classed by status", () => {
    render(<SubTaskMarker issue={parent(mixed)} onOpen={() => {}} />);
    const ticks = [...marker().querySelectorAll(".sm-bar i")];
    expect(ticks.map((tick) => tick.className)).toEqual(["done", "in_progress", "blocked", "in_review"]);
  });

  it("keeps the given order when it is not the status order", () => {
    const order = [sub("A", "in_review"), sub("B", "todo"), sub("C", "done")];
    render(<SubTaskMarker issue={parent(order)} onOpen={() => {}} />);
    expect([...marker().querySelectorAll(".sm-bar i")].map((tick) => tick.className)).toEqual(["in_review", "todo", "done"]);
  });

  it("shows each signal, with its own icon and name, when it applies", () => {
    render(<SubTaskMarker issue={parent([...mixed, sub("REL-115", "blocked")])} onOpen={() => {}} />);
    const blocked = screen.getByRole("img", { name: "2 sub-tasks blocked" });
    const review = screen.getByRole("img", { name: "1 sub-task in review" });
    expect(blocked.querySelector("svg")).not.toBeNull();
    expect(review.querySelector("svg")).not.toBeNull();
    expect(blocked.innerHTML).not.toBe(review.innerHTML);
    expect(screen.getByLabelText("An agent is working on a sub-task")).toBeTruthy();
  });

  it("shows no signal when every sub-task is done", () => {
    render(<SubTaskMarker issue={parent([sub("A", "done"), sub("B", "done")])} onOpen={() => {}} />);
    expect(marker().textContent).toContain("2/2");
    expect(screen.queryByRole("img", { name: /blocked|in review/ })).toBeNull();
    expect(screen.queryByLabelText("An agent is working on a sub-task")).toBeNull();
  });

  it("opens on a click without reaching the card around it", async () => {
    const onOpen = vi.fn();
    const card = vi.fn();
    const issue = parent(mixed);
    render(
      <button type="button" onClick={card}>
        <SubTaskMarker issue={issue} onOpen={onOpen} />
      </button>,
    );
    await userEvent.click(marker());
    expect(onOpen).toHaveBeenCalledWith(issue, marker());
    expect(card).not.toHaveBeenCalled();
  });

  it("opens on Enter and on Space without reaching the card around it", () => {
    const onOpen = vi.fn();
    const card = vi.fn();
    render(
      <div onClick={card} onKeyDown={card}>
        <SubTaskMarker issue={parent(mixed)} onOpen={onOpen} />
      </div>,
    );
    fireEvent.keyDown(marker(), { key: "Enter" });
    fireEvent.keyDown(marker(), { key: " " });
    expect(onOpen).toHaveBeenCalledTimes(2);
    expect(card).not.toHaveBeenCalled();
  });
});
