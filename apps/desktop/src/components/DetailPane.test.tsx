/**
 * DetailPane (iPad plan D9, P4, P5): on the Mac and the phone it is only its
 * children; on a tablet it is `.detail-pane` with a bar holding the close
 * button first and the title, and Escape does what the button does unless a
 * dialog, a menu, the palette or a sheet is open, or the key was pressed in a
 * field.
 */
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import DetailPane from "./DetailPane";

afterEach(() => {
  for (const node of document.querySelectorAll("[data-overlay]")) node.remove();
});

function pane(closable = true) {
  const onClose = vi.fn();
  const view = render(
    <div data-testid="host">
      <DetailPane closable={closable} title="Inbox" label="Close Inbox detail" onClose={onClose}>
        <p>The item</p>
        <input aria-label="Answer" />
      </DetailPane>
    </div>,
  );
  return { onClose, ...view };
}

/** Puts an element on the page the way a dialog, menu, palette or sheet does. */
function overlay(html: string) {
  const holder = document.createElement("div");
  holder.dataset.overlay = "";
  holder.innerHTML = html;
  document.body.append(holder);
}

describe("DetailPane that cannot close", () => {
  it("renders the children and nothing else", () => {
    const { onClose } = pane(false);
    const host = screen.getByTestId("host");
    expect(host.children).toHaveLength(2);
    expect(host.firstElementChild?.tagName).toBe("P");
    expect(document.querySelector(".detail-pane")).toBeNull();
    expect(screen.queryByRole("button")).toBeNull();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe("DetailPane that can close", () => {
  it("wraps the children in .detail-pane under a bar with the close button first and the title", () => {
    pane();
    const root = document.querySelector(".detail-pane") as HTMLElement;
    expect(root).toBeTruthy();
    const bar = root.querySelector(".detail-pane-bar") as HTMLElement;
    expect(bar).toBeTruthy();
    expect(root.firstElementChild).toBe(bar);
    const close = screen.getByRole("button", { name: "Close Inbox detail" });
    expect(bar.querySelector("button")).toBe(close);
    expect(bar.querySelector(".detail-pane-title")?.textContent).toBe("Inbox");
    expect(root.contains(screen.getByText("The item"))).toBe(true);
  });

  it("calls onClose from the close button", async () => {
    const { onClose } = pane();
    await userEvent.click(screen.getByRole("button", { name: "Close Inbox detail" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("calls onClose on Escape", () => {
    const { onClose } = pane();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("ignores other keys", () => {
    const { onClose } = pane();
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it.each([
    ["an open dialog", "<dialog open></dialog>"],
    ["a context menu", '<div class="ctx-menu"></div>'],
    ["the palette", '<div class="palette"></div>'],
    ["a sheet", '<div class="sel-scrim"></div>'],
  ])("leaves Escape to %s", (_, html) => {
    const { onClose } = pane();
    overlay(html);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("leaves Escape pressed in a field alone", () => {
    const { onClose } = pane();
    fireEvent.keyDown(screen.getByRole("textbox", { name: "Answer" }), { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("stops listening once unmounted", () => {
    const { onClose, unmount } = pane();
    unmount();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });
});
