/**
 * SidePanel on a tablet (iPad plan D10): always docked beside the board or
 * list, whatever the page asks, never maximized, and its header holds only
 * the title, the actions and one close button.
 */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { atTablet, leaveTablet } from "../test/tablet";
import SidePanel from "./SidePanel";

afterEach(() => leaveTablet());

function setup(props: { docked?: boolean; onDockChange?: (docked: boolean) => void } = {}) {
  const onClose = vi.fn();
  render(
    <SidePanel label="Task HUL-1" title="HUL-1" actions={<button type="button">Run</button>} onClose={onClose} {...props}>
      <p>Body</p>
    </SidePanel>,
  );
  return onClose;
}

const panel = () => screen.getByRole("dialog", { name: "Task HUL-1" });
const buttonNames = () => [...panel().querySelectorAll("button")].map((button) => button.getAttribute("aria-label") ?? button.textContent);

describe("SidePanel on a tablet", () => {
  it.each([
    ["not asked to dock", {}],
    ["asked to float", { docked: false, onDockChange: () => {} }],
    ["asked to dock", { docked: true, onDockChange: () => {} }],
  ])("is docked when %s", async (_, props) => {
    await atTablet();
    setup(props);
    expect(panel().className).toBe("side-panel docked");
  });

  it("has the title, the actions and a close button, with no dock, maximize or Back", async () => {
    await atTablet();
    setup({ docked: false, onDockChange: vi.fn() });
    expect(panel().querySelector(".side-panel-title")?.textContent).toBe("HUL-1");
    expect(buttonNames()).toEqual(["Run", "Close (Esc)"]);
    expect(screen.queryByRole("button", { name: /Dock the panel|Float the panel/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Maximize panel|Restore panel size/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  });

  it("closes from its close button", async () => {
    await atTablet();
    const onClose = setup();
    await userEvent.click(screen.getByRole("button", { name: "Close (Esc)" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("stays open on a click beside it", async () => {
    await atTablet();
    const onClose = setup();
    await userEvent.click(document.body);
    expect(onClose).not.toHaveBeenCalled();
  });
});
