import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import ReleaseTasks from "./ReleaseTasks";

const tasks = [
  { issueId: "i3", key: "EX-3", title: "Sort the inbox by age" },
  { issueId: "i4", key: "EX-4", title: "Keep the last filter" },
  { issueId: "i5", key: "EX-5", title: "Quieter sounds" },
];

describe("ReleaseTasks", () => {
  it("counts the ticked tasks and ticks a row per task", async () => {
    const onTick = vi.fn();
    render(<ReleaseTasks tasks={tasks} leftOut={["i4"]} onTick={onTick} />);
    expect(screen.getByText(/In the notes · 2 of 3/)).toBeTruthy();
    expect(screen.getByText("Unticked tasks stay out of the release notes.")).toBeTruthy();
    const box = screen.getByRole("checkbox", { name: /EX-4.*Keep the last filter/ }) as HTMLInputElement;
    expect(box.checked).toBe(false);
    expect((screen.getByRole("checkbox", { name: /EX-3/ }) as HTMLInputElement).checked).toBe(true);
    await userEvent.click(screen.getByRole("checkbox", { name: /EX-5/ }));
    expect(onTick).toHaveBeenCalledWith("i5");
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
