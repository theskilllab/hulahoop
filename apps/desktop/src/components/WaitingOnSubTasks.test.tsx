import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SubTaskSummary } from "../api";
import WaitingOnSubTasks from "./WaitingOnSubTasks";

// Contract (plan, Contracts and Done when 1, 2): the card a parent blocked by
// its sub-tasks shows in place of the ordinary blocked card. It names every
// blocked sub-task, each key a link that opens it, and offers nothing to do on
// the parent itself: no button, no word about resuming, turns or the workflow.

afterEach(cleanup);

const sub = (key: string, status: string): SubTaskSummary =>
  ({ id: `id-${key}`, key, title: `Title ${key}`, status, assignee: null, currentRun: null }) as SubTaskSummary;

const show = (subTasks: SubTaskSummary[], onOpen = vi.fn()) => {
  render(<WaitingOnSubTasks issue={{ subTasks }} onOpen={onOpen} />);
  return { onOpen, card: screen.getByRole("region", { name: "Why the task is blocked" }) };
};

/** The card's text with runs of white space collapsed, as a reader sees it. */
const text = (node: HTMLElement) => (node.textContent ?? "").replace(/\s+/g, " ");

describe("WaitingOnSubTasks", () => {
  it("heads the card with what the task waits on", () => {
    const { card } = show([sub("HUL-192", "blocked")]);
    expect(within(card).getByText("Waiting on its sub-tasks")).toBeTruthy();
    expect(card.classList.contains("blocked-q")).toBe(true);
    expect(card.classList.contains("qa-reason")).toBe(true);
  });

  it("names one blocked sub-task: K is blocked.", () => {
    const { card } = show([sub("HUL-190", "done"), sub("HUL-192", "blocked")]);
    expect(text(card)).toContain("HUL-192 is blocked.");
  });

  it("names two: K1 and K2 are blocked.", () => {
    const { card } = show([sub("HUL-192", "blocked"), sub("HUL-195", "blocked")]);
    expect(text(card)).toContain("HUL-192 and HUL-195 are blocked.");
  });

  it("names three and more, every one, none counted away: K1, K2 and K3 are blocked.", () => {
    const { card } = show([sub("HUL-1", "blocked"), sub("HUL-2", "blocked"), sub("HUL-3", "blocked"), sub("HUL-4", "blocked")]);
    expect(text(card)).toContain("HUL-1, HUL-2, HUL-3 and HUL-4 are blocked.");
    expect(text(card)).not.toMatch(/\+\d/);
  });

  it("does not name a sub-task that is done, running or in review", () => {
    const { card } = show([sub("HUL-190", "done"), sub("HUL-191", "in_progress"), sub("HUL-193", "in_review"), sub("HUL-192", "blocked")]);
    for (const key of ["HUL-190", "HUL-191", "HUL-193"]) expect(text(card)).not.toContain(key);
  });

  it("makes each key a link that opens that sub-task, titled with its title", () => {
    const { card, onOpen } = show([sub("HUL-192", "blocked"), sub("HUL-195", "blocked")]);
    const link = within(card).getByRole("button", { name: "HUL-195" });
    expect(link.classList.contains("link")).toBe(true);
    expect(link.getAttribute("title")).toBe("Title HUL-195");
    fireEvent.click(link);
    expect(onOpen).toHaveBeenCalledWith("id-HUL-195");
    fireEvent.click(within(card).getByRole("button", { name: "HUL-192" }));
    expect(onOpen).toHaveBeenLastCalledWith("id-HUL-192");
  });

  it("offers no action and says nothing about resuming, turns or the workflow", () => {
    const { card } = show([sub("HUL-192", "blocked")]);
    const buttons = within(card).getAllByRole("button");
    expect(buttons.map((button) => button.textContent)).toEqual(["HUL-192"]);
    expect(text(card)).not.toMatch(/resum|turn|workflow/i);
  });

  it("leaves the sentence out when no sub-task is blocked (a stale read)", () => {
    const { card } = show([sub("HUL-190", "done")]);
    expect(text(card)).not.toMatch(/is blocked|are blocked/);
    expect(within(card).queryAllByRole("button")).toHaveLength(0);
  });
});
