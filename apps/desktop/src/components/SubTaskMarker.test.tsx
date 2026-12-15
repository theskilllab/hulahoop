import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { IssueSummary, SubTaskSummary } from "../api";
import { atPhoneWidth, resetWidth } from "../test/device";
import SubTaskMarker from "./SubTaskMarker";
import markerCss from "./SubTaskMarker.css?raw";
import { StatusIcon } from "./TaskBits";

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

// Contract (plan "a fixed-width sub-task marker", D1 to D6): the bar is 48px
// whatever the number of sub-tasks; up to 12 it holds one tick each, above 12
// one bar divided into runs of neighbouring sub-tasks with the same status; a
// blocked sub-task shows the round Blocked status icon and the tooltips name it.
// jsdom does not lay out, so the width is read from the stylesheet's text.

/** Bodies of the rules in the marker's sheet that list exactly `selector`. */
const cssBodies = (selector: string) =>
  [...markerCss.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter((match) => match[1].split(",").map((part) => part.trim().replace(/\s+/g, " ")).includes(selector))
    .map((match) => match[2]);
const declaresIn = (selector: string, property: string, value: string) =>
  cssBodies(selector).some((body) => new RegExp(`(^|[;\\s])${property}:\\s*${value.replace(/[()]/g, "\\$&")}\\s*(;|$)`).test(body.trim()));

const many = (count: number, status = "todo") => Array.from({ length: count }, (_, n) => sub(`S-${n + 1}`, status));
const bar = () => marker().querySelector<HTMLElement>(".sm-bar")!;
const parts = () => [...bar().querySelectorAll<HTMLElement>("i")];

describe("the marker's bar keeps one width", () => {
  it.each([2, 12, 16])("with %i sub-tasks carries no inline width, on the bar or on a part", (count) => {
    render(<SubTaskMarker issue={parent(many(count))} onOpen={() => {}} />);
    expect(bar()).not.toBeNull();
    expect(bar().style.width).toBe("");
    for (const part of parts()) expect(part.style.width).toBe("");
  });

  it("is 48px wide in the stylesheet, and the ticks share it with no width of their own", () => {
    expect(declaresIn(".submark", "--sm-bar-w", "48px")).toBe(true);
    expect(declaresIn(".sm-bar", "width", "var(--sm-bar-w)")).toBe(true);
    expect(declaresIn(".sm-bar i", "flex", "1 1 0")).toBe(true);
    expect(cssBodies(".sm-bar i").some((body) => /(^|[;\s])width:/.test(body))).toBe(false);
  });

  it("keeps the divided bar rounded as a whole, with square parts and no gap", () => {
    expect(declaresIn(".sm-bar.divided", "gap", "0")).toBe(true);
    expect(declaresIn(".sm-bar.divided i", "border-radius", "0")).toBe(true);
  });
});

describe("ticks up to 12 sub-tasks, one divided bar above", () => {
  it.each([2, 12])("draws %i ticks for %i sub-tasks, not divided and with no flex-grow", (count) => {
    render(<SubTaskMarker issue={parent(many(count))} onOpen={() => {}} />);
    expect(bar().classList.contains("divided")).toBe(false);
    expect(parts()).toHaveLength(count);
    for (const part of parts()) expect(part.style.flexGrow).toBe("");
  });

  it("draws 16 sub-tasks as one divided bar, a part per run in order, sized by count", () => {
    const subs = [...many(3, "done"), sub("B-1", "blocked"), sub("B-2", "blocked"), ...many(11, "todo").map((s, n) => ({ ...s, id: `t${n}`, key: `T-${n}` }))];
    render(<SubTaskMarker issue={parent(subs)} onOpen={() => {}} />);
    expect(bar().classList.contains("divided")).toBe(true);
    expect(parts().map((part) => part.className)).toEqual(["done", "blocked", "todo"]);
    expect(parts().map((part) => part.style.flexGrow)).toEqual(["3", "2", "11"]);
    expect(marker().textContent).toContain("3/16");
  });

  it("does not merge runs of one status across the order", () => {
    const subs = [sub("A", "todo"), sub("B", "done"), ...many(14, "todo")];
    render(<SubTaskMarker issue={parent(subs)} onOpen={() => {}} />);
    expect(parts().map((part) => part.className)).toEqual(["todo", "done", "todo"]);
    expect(parts().map((part) => part.style.flexGrow)).toEqual(["1", "1", "14"]);
    expect(marker().textContent).toContain("1/16");
  });
});

describe("a blocked sub-task on the marker", () => {
  it("shows the round Blocked status icon and names the blocked sub-tasks in both tooltips", () => {
    render(<SubTaskMarker issue={parent([...mixed, sub("REL-115", "blocked")])} onOpen={() => {}} />);
    const signal = screen.getByRole("img", { name: "2 sub-tasks blocked" });
    const svg = signal.querySelector("svg")!;
    expect(svg.classList.contains("sg")).toBe(true);
    expect(svg.classList.contains("blocked")).toBe(true);
    expect(svg.querySelector("circle")).not.toBeNull();
    const { container: alone } = render(<StatusIcon status="blocked" size={12} />);
    expect(signal.innerHTML).toBe(alone.innerHTML);
    expect(signal.title).toBe("Blocked: REL-113, REL-115");
    expect(marker().title).toBe("1 of 5 sub-tasks done. Blocked: REL-113, REL-115");
    expect(marker().getAttribute("aria-label")).toBe("1 of 5 sub-tasks done. Show the list");
  });

  it("keeps the summary alone as the tooltip when none is blocked", () => {
    render(<SubTaskMarker issue={parent([sub("A", "done"), sub("B", "todo")])} onOpen={() => {}} />);
    expect(marker().title).toBe("1 of 2 sub-tasks done");
  });
});
