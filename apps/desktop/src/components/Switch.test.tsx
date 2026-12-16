/** The phone's on/off switch: a button with the switch role, named by its label, that asks for the other state. */
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import Switch from "./Switch";

describe("Switch", () => {
  it("is a button with the switch role, named by its label and showing its state", () => {
    const { rerender } = render(<Switch checked label="Play sounds" onChange={() => undefined} />);
    const control = screen.getByRole("switch", { name: "Play sounds" });
    expect(control.tagName).toBe("BUTTON");
    expect(control.getAttribute("type")).toBe("button");
    expect(control.classList.contains("switch")).toBe(true);
    expect(control.getAttribute("aria-checked")).toBe("true");
    rerender(<Switch checked={false} label="Play sounds" onChange={() => undefined} />);
    expect(control.getAttribute("aria-checked")).toBe("false");
  });

  it("asks for the other state on a press", async () => {
    const onChange = vi.fn();
    const { rerender } = render(<Switch checked label="Play sounds" onChange={onChange} />);
    await userEvent.click(screen.getByRole("switch"));
    expect(onChange).toHaveBeenLastCalledWith(false);
    rerender(<Switch checked={false} label="Play sounds" onChange={onChange} />);
    await userEvent.click(screen.getByRole("switch"));
    expect(onChange).toHaveBeenLastCalledWith(true);
    expect(onChange).toHaveBeenCalledTimes(2);
  });
});
