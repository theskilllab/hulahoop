/** The bottom sheet: a modal dialog named by its title that Done, Escape and the backdrop close. */
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, describe, expect, it, vi } from "vitest";
import Sheet from "./Sheet";

beforeAll(() => {
  // jsdom has no modal dialogs; these stand in as the Settings tests do.
  HTMLDialogElement.prototype.showModal = function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close = function close(this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
});

function setup() {
  const onClose = vi.fn();
  render(
    <Sheet title="Filters" onClose={onClose}>
      <button type="button">Inside</button>
    </Sheet>,
  );
  return { onClose, sheet: screen.getByRole("dialog", { name: "Filters" }) as HTMLDialogElement };
}

describe("Sheet", () => {
  it("opens as a modal dialog named by its title, with its content and the title shown", () => {
    const { sheet } = setup();
    expect(sheet.tagName).toBe("DIALOG");
    expect(sheet.open).toBe(true);
    expect(sheet.classList.contains("bottom-sheet")).toBe(true);
    expect(sheet.classList.contains("sheet")).toBe(false);
    expect(sheet.textContent).toContain("Filters");
    expect(screen.getByRole("button", { name: "Inside" })).toBeTruthy();
  });

  it("closes once from Done", async () => {
    const { onClose } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes once from Escape", () => {
    const { onClose, sheet } = setup();
    // A modal dialog answers Escape with `cancel`; jsdom does not send it by itself.
    fireEvent(sheet, new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes once from a click on the backdrop, and not from a click inside", async () => {
    const { onClose, sheet } = setup();
    await userEvent.click(screen.getByRole("button", { name: "Inside" }));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(sheet);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("names its closing button by `close`, with no Done, and closes from it", async () => {
    const onClose = vi.fn();
    render(
      <Sheet title="Workspace settings" close="Cancel" onClose={onClose}>
        <p>Form</p>
      </Sheet>,
    );
    expect(screen.queryByRole("button", { name: "Done" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
