import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import SidePanel from "./SidePanel";

const DOCK = "Dock the panel beside the page";
const FLOAT = "Float the panel over the page";

function renderPanel(props: { docked?: boolean; onDockChange?: (docked: boolean) => void; onClose?: () => void }) {
  const onClose = props.onClose ?? vi.fn();
  render(
    <div>
      <button type="button">Outside</button>
      <SidePanel label="Task HUL-1" title="HUL-1" onClose={onClose} docked={props.docked} onDockChange={props.onDockChange}>
        <p>Body</p>
      </SidePanel>
    </div>,
  );
  return onClose;
}

/** Owns `docked` the way the Tasks screen does. */
function Docking() {
  const [docked, setDocked] = useState(false);
  return (
    <div>
      <SidePanel label="Task HUL-1" title="HUL-1" onClose={() => {}} docked={docked} onDockChange={setDocked}>
        <p>Body</p>
      </SidePanel>
    </div>
  );
}

describe("SidePanel docking", () => {
  it("has no dock button without onDockChange", () => {
    renderPanel({});
    expect(screen.queryByRole("button", { name: DOCK })).toBeNull();
    expect(screen.queryByRole("button", { name: FLOAT })).toBeNull();
  });

  it("offers to dock a floating panel, left of maximize", async () => {
    const onDockChange = vi.fn();
    renderPanel({ docked: false, onDockChange });
    const dock = screen.getByRole("button", { name: DOCK });
    expect(dock.getAttribute("aria-pressed")).toBe("false");
    expect(dock.getAttribute("title")).toBe("Dock beside the page");
    const maximize = screen.getByRole("button", { name: "Maximize panel" });
    expect(dock.compareDocumentPosition(maximize) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    await userEvent.click(dock);
    expect(onDockChange).toHaveBeenCalledWith(true);
  });

  it("offers to float a docked panel and has no maximize", async () => {
    const onDockChange = vi.fn();
    renderPanel({ docked: true, onDockChange });
    expect(screen.getByRole("dialog").classList.contains("docked")).toBe(true);
    const float = screen.getByRole("button", { name: FLOAT });
    expect(float.getAttribute("aria-pressed")).toBe("true");
    expect(float.getAttribute("title")).toBe("Float over the page");
    expect(screen.queryByRole("button", { name: "Maximize panel" })).toBeNull();
    await userEvent.click(float);
    expect(onDockChange).toHaveBeenCalledWith(false);
  });

  it("un-maximizes when docked and is neither docked nor maximized when floated again", async () => {
    render(<Docking />);
    const dialog = screen.getByRole("dialog");
    await userEvent.click(screen.getByRole("button", { name: "Maximize panel" }));
    expect(dialog.classList.contains("max")).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: DOCK }));
    expect(dialog.classList.contains("docked")).toBe(true);
    expect(dialog.classList.contains("max")).toBe(false);
    await userEvent.click(screen.getByRole("button", { name: FLOAT }));
    expect(dialog.classList.contains("docked")).toBe(false);
    expect(dialog.classList.contains("max")).toBe(false);
  });

  it("stays open on a click beside it while docked", async () => {
    const onClose = renderPanel({ docked: true, onDockChange: vi.fn() });
    await userEvent.click(screen.getByRole("button", { name: "Outside" }));
    expect(onClose).not.toHaveBeenCalled();
  });

  it("closes on a click beside it while floating", async () => {
    const onClose = renderPanel({ docked: false, onDockChange: vi.fn() });
    await userEvent.click(screen.getByRole("button", { name: "Outside" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes on Escape while docked", () => {
    const onClose = renderPanel({ docked: true, onDockChange: vi.fn() });
    const dialog = screen.getByRole("dialog");
    expect(document.activeElement).toBe(dialog);
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
