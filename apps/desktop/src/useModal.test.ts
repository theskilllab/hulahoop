import { describe, expect, it, vi } from "vitest";
import { closeModal } from "./useModal";

function dialogWith(close: () => void) {
  const node = document.createElement("dialog");
  node.close = close;
  return node;
}

describe("closeModal", () => {
  it("closes a dialog that is on the page", () => {
    const close = vi.fn();
    const node = dialogWith(close);
    document.body.append(node);
    closeModal(node);
    expect(close).toHaveBeenCalledOnce();
    node.remove();
  });

  it("leaves a dialog that was already taken off the page", () => {
    const close = vi.fn();
    closeModal(dialogWith(close));
    expect(close).not.toHaveBeenCalled();
  });

  it("does nothing without a dialog", () => {
    expect(() => closeModal(null)).not.toThrow();
  });
});
