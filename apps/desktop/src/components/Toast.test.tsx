import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useToast } from "./Toast";

let show: ReturnType<typeof useToast>[1];

function Host() {
  const [node, showToast] = useToast();
  show = showToast;
  return <div>{node}</div>;
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

const say = (...args: Parameters<typeof show>) => act(() => show(...args));
const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));

describe("a toast that can be undone", () => {
  it("shows no Undo button without an undo", () => {
    render(<Host />);
    say("Saved");
    expect(screen.getByRole("status").textContent).toContain("Saved");
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("shows an Undo button with an undo", () => {
    render(<Host />);
    say("Added HUL-5 to HUL-1", false, () => {});
    expect(screen.getByRole("status").textContent).toContain("Added HUL-5 to HUL-1");
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
  });

  it("calls the undo once and hides the toast on a click", () => {
    const undo = vi.fn();
    render(<Host />);
    say("Linked HUL-5 to HUL-1", false, undo);
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(undo).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Linked HUL-5 to HUL-1")).toBeNull();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("stays 5000 ms with Undo", () => {
    render(<Host />);
    say("HUL-5 is now a separate task", false, () => {});
    wait(4900);
    expect(screen.queryByText("HUL-5 is now a separate task")).not.toBeNull();
    wait(200);
    expect(screen.queryByText("HUL-5 is now a separate task")).toBeNull();
  });

  it("still stays 2600 ms without Undo", () => {
    render(<Host />);
    say("Saved");
    wait(2500);
    expect(screen.queryByText("Saved")).not.toBeNull();
    wait(200);
    expect(screen.queryByText("Saved")).toBeNull();
  });
});
