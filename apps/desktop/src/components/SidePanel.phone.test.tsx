import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { atPhoneWidth, resetWidth } from "../test/device";
import SidePanel from "./SidePanel";

// Contract: the plan's `SidePanel` on a phone — full screen with a Back button
// first in its header, no maximize, dock or close, never maximized or docked,
// and Escape still closes it.

afterEach(() => resetWidth());

function setup(docked = false) {
  const onClose = vi.fn();
  render(
    <SidePanel label="Task HUL-1" title="HUL-1" onClose={onClose} docked={docked} onDockChange={() => {}}>
      <p>Body</p>
    </SidePanel>,
  );
  return onClose;
}

const panel = () => screen.getByRole("dialog", { name: "Task HUL-1" });

describe("SidePanel on a phone", () => {
  it("starts its header with Back and has no maximize, dock or close", () => {
    atPhoneWidth();
    setup();
    const back = screen.getByRole("button", { name: "Back" });
    expect(back.classList.contains("side-panel-back")).toBe(true);
    const buttons = panel().querySelectorAll("button");
    expect(buttons[0]).toBe(back);
    expect(screen.queryByRole("button", { name: "Maximize panel" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Dock the panel|Float the panel/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Close (Esc)" })).toBeNull();
  });

  it("is never docked, even when the page asks for it", () => {
    atPhoneWidth();
    setup(true);
    expect(panel().className).toBe("side-panel");
  });

  it("closes from Back and from Escape", async () => {
    atPhoneWidth();
    const onClose = setup();
    await userEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(panel(), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});

describe("SidePanel at the Mac width", () => {
  it("keeps its maximize, dock and close buttons and has no Back", () => {
    setup();
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
    expect(screen.getByRole("button", { name: "Maximize panel" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Dock the panel beside the page" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Close (Esc)" })).toBeTruthy();
  });
});
