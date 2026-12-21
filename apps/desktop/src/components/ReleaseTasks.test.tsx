import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import ReleaseTasks from "./ReleaseTasks";

const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age", status: "done", prNumber: 41 },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter", status: "done", prNumber: null },
  { issueId: "i5", key: "EX-5", title: "Quieter sounds", status: "done", prNumber: null },
];

describe("ReleaseTasks", () => {
  it("counts the ticked tasks and ticks a row per task", async () => {
    const onTick = vi.fn();
    render(<ReleaseTasks tasks={tasks} leftOut={["i4"]} onTick={onTick} />);
    expect(screen.getByText(/Included tasks · 2 of 3/)).toBeTruthy();
    expect(screen.getByText("Unticked tasks stay out of the release notes. Use this for fixes you don't want to announce.")).toBeTruthy();
    const box = screen.getByRole("checkbox", { name: /EX-4.*Keep the last filter/ }) as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect((screen.getByRole("checkbox", { name: /EX-3/ }) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(screen.getByRole("checkbox", { name: /EX-5/ }));
    expect(onTick).toHaveBeenCalledWith("i5");
  });

  it("shows each row's status icon, key, title, and its pull request only when it has one", () => {
    render(<ReleaseTasks tasks={tasks} leftOut={[]} onTick={() => {}} />);
    for (const task of tasks) {
      const row = screen.getByRole("checkbox", { name: new RegExp(task.key) }).closest("label") as HTMLElement;
      expect(row.querySelector(`svg.sg.${task.status}`), `${task.key}'s status icon`).not.toBeNull();
      expect(within(row).getByText(task.key)).toBeTruthy();
      expect(within(row).getByText(task.title)).toBeTruthy();
      const numbers = [...row.querySelectorAll("span")].filter((span) => span.textContent?.startsWith("#"));
      expect(numbers.map((span) => span.textContent), `${task.key}'s pull request`).toEqual(task.prNumber === null ? [] : [`#${task.prNumber}`]);
    }
  });

  it("says so when nothing finished since the last release", () => {
    render(<ReleaseTasks tasks={[]} leftOut={[]} onTick={() => {}} />);
    expect(screen.getByText("No finished tasks since the last release.")).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("can be read-only", () => {
    render(<ReleaseTasks tasks={tasks} leftOut={[]} onTick={() => {}} disabled />);
    for (const box of screen.getAllByRole("checkbox")) expect((box as HTMLInputElement).disabled).toBe(true);
  });
});
