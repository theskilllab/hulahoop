import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import TaskLoadState from "./TaskLoadState";

// Contract (plan D7): loading and failure of the task list, drawn with the
// existing `.empty` class; "Try again" is disabled while the retry runs.

describe("TaskLoadState", () => {
  it("says the tasks are loading", () => {
    const { container } = render(<TaskLoadState load={{ state: "loading" }} />);
    const status = screen.getByRole("status");
    expect(status.textContent).toContain("Loading tasks…");
    expect(status.classList.contains("empty")).toBe(true);
    expect(container.querySelector("button")).toBeNull();
  });

  it("says the load failed, with the message and a retry", async () => {
    let settle: () => void = () => {};
    const onRetry = vi.fn(() => new Promise<void>((resolve) => (settle = resolve)));
    render(<TaskLoadState load={{ state: "failed", message: "server said no" }} onRetry={onRetry} />);
    const alert = screen.getByRole("alert");
    expect(alert.classList.contains("empty")).toBe(true);
    expect(alert.textContent).toContain("Could not load tasks");
    expect(alert.textContent).toContain("server said no");

    const retry = screen.getByRole("button", { name: "Try again" }) as HTMLButtonElement;
    expect(retry.disabled).toBe(false);
    await userEvent.click(retry);
    expect(onRetry).toHaveBeenCalledTimes(1);
    expect(retry.disabled).toBe(true);
    await act(async () => settle());
    expect(retry.disabled).toBe(false);
  });
});
