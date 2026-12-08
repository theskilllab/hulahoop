import { createEvent, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useFileDragOver } from "./useFileDragOver";

function Panel() {
  const { dragging, handlers } = useFileDragOver();
  return (
    <div data-testid="panel" {...handlers}>
      <span data-testid="inner">inside</span>
      <output data-testid="state">{dragging ? "dragging" : "idle"}</output>
    </div>
  );
}

const files = { types: ["Files"], files: [] };
const state = () => screen.getByTestId("state").textContent;

// jsdom drops `relatedTarget` from a drag event's init, so it is set by hand.
function leave(from: Element, to: Element) {
  const event = createEvent.dragLeave(from, { dataTransfer: files });
  Object.defineProperty(event, "relatedTarget", { value: to });
  fireEvent(from, event);
}

describe("useFileDragOver", () => {
  it("is set while a file is dragged into the panel", () => {
    render(<Panel />);
    expect(state()).toBe("idle");
    fireEvent.dragEnter(screen.getByTestId("panel"), { dataTransfer: files });
    expect(state()).toBe("dragging");
  });

  it("is set by a dragover too, so a lost dragenter does not leave it off", () => {
    render(<Panel />);
    fireEvent.dragOver(screen.getByTestId("panel"), { dataTransfer: files });
    expect(state()).toBe("dragging");
  });

  it("stays set when the drag moves onto a child of the panel", () => {
    render(<Panel />);
    const panel = screen.getByTestId("panel");
    fireEvent.dragEnter(panel, { dataTransfer: files });
    leave(panel, screen.getByTestId("inner"));
    expect(state()).toBe("dragging");
  });

  it("clears when the drag leaves the panel", () => {
    render(<Panel />);
    const panel = screen.getByTestId("panel");
    fireEvent.dragEnter(panel, { dataTransfer: files });
    leave(panel, document.body);
    expect(state()).toBe("idle");
  });

  it("clears on a drop", () => {
    render(<Panel />);
    const panel = screen.getByTestId("panel");
    fireEvent.dragEnter(panel, { dataTransfer: files });
    fireEvent.drop(panel, { dataTransfer: files });
    expect(state()).toBe("idle");
  });

  it("ignores a drag that carries no files", () => {
    render(<Panel />);
    const panel = screen.getByTestId("panel");
    fireEvent.dragEnter(panel, { dataTransfer: { types: ["text/plain"], files: [] } });
    fireEvent.dragOver(panel, { dataTransfer: { types: ["text/plain"], files: [] } });
    expect(state()).toBe("idle");
  });

  it("never accepts the drop itself", () => {
    render(<Panel />);
    const accepted = !fireEvent.dragOver(screen.getByTestId("panel"), { dataTransfer: files });
    expect(accepted).toBe(false);
  });
});
